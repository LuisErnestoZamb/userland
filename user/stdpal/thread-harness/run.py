#!/usr/bin/env python3
"""Compile and prove the exact generated Reemplazo thread and futex backends.

Run from user/stdpal/:

    python3 thread-harness/run.py

The generated rust-src tree and all binaries/logs stay under target/. The
tracked patches are never edited by the mutation sweep; the fake kernel
lives in `harness.rs`, so its five kernel-layer mutations edit that file
temporarily and restore it — same restore-and-verify discipline, one extra
restored path.

Gates: the patch series prepares, the harness compiles with
`-D warnings`, 28 tests pass, and each of the sixteen required mutations turns
the suite red for its named witness. The thread/futex/yield/clock numbers
and the per-process mapping cap are re-read from the live kernel sources on
every run and pinned against the backends' own constants, and the seam's
`in("rdx") a3` / `in("r10") a4` lines (the real trampoline the harness
cannot execute) are source-pinned the same way — a drift on either side
fails closed.
"""

from __future__ import annotations

import os
from pathlib import Path
import re
import shlex
import subprocess
import sys

STDPAL = Path(__file__).resolve().parent.parent
REPO = STDPAL.parent.parent
# D-56 split: kernel/ lives in the sibling kernel repository. The thread
# numbers are the kernel's ABI, so they are read there.
KERNEL_REPO = Path(os.environ.get("REEMPLAZO_KERNEL_REPO") or (REPO.parent / "reemplazo"))
KERNEL_THREAD = KERNEL_REPO / "kernel/src/userland/thread.rs"
KERNEL_SYSCALL = KERNEL_REPO / "kernel/src/userland/syscall.rs"
MMPOLICY = KERNEL_REPO / "mmpolicy/src/lib.rs"
OUT = STDPAL / "target" / "thread-harness"
LOGS = OUT / "logs"
TREE = STDPAL / "target/stdpal/rust-src/library"
THREAD_PAL = TREE / "std/src/sys/thread/reemplazo.rs"
FUTEX_PAL = TREE / "std/src/sys/sync/futex/reemplazo.rs"
SEAM = TREE / "std/src/sys/reemplazo.rs"
KEY_PAL = TREE / "std/src/sys/thread_local/key/reemplazo.rs"
HARNESS = STDPAL / "thread-harness/harness.rs"

EXPECTED_TESTS = "test result: ok. 28 passed;"


def run(
    command: list[str],
    log: Path,
    expected: int | None = 0,
    timeout: int = 300,
) -> subprocess.CompletedProcess[str]:
    """Run a command with separated streams (alloc run.py's N3 lesson) and a
    wall-clock bound so a runaway loop goes red instead of hanging."""
    printable = shlex.join(command)
    try:
        result = subprocess.run(
            command,
            cwd=STDPAL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env={key: value for key, value in os.environ.items()},
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired as error:
        log.parent.mkdir(parents=True, exist_ok=True)
        log.write_text(
            f"$ {printable}\nTIMEOUT after {timeout}s\n"
            f"[stdout]\n{error.stdout or ''}\n[stderr]\n{error.stderr or ''}\n",
            encoding="utf-8",
        )
        raise RuntimeError(f"{printable}: timed out after {timeout}s; see {log}") from error
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_text(
        f"$ {printable}\n[stdout]\n{result.stdout}\n[stderr]\n{result.stderr}\n"
        f"[exit {result.returncode}]\n",
        encoding="utf-8",
    )
    if expected is not None and result.returncode != expected:
        print(result.stdout, end="", file=sys.stderr)
        print(result.stderr, end="", file=sys.stderr)
        raise RuntimeError(
            f"{printable}: exit {result.returncode}, expected {expected}; see {log}"
        )
    return result


def source_int(source: str, name: str) -> tuple[int, int]:
    match = re.search(
        rf"^\s*(?:pub\s+)?const\s+{re.escape(name)}\s*:\s*(?:usize|u64|i64)\s*=\s*([0-9_]+)\s*;",
        source,
        flags=re.MULTILINE,
    )
    if match is None:
        raise RuntimeError(f"cannot re-read integer constant {name}")
    return int(match.group(1).replace("_", ""), 10), source.count("\n", 0, match.start()) + 1


def generate_caps() -> dict[str, int]:
    """Re-read the live thread ABI from the kernel sources (read-only)."""
    thread = KERNEL_THREAD.read_text(encoding="utf-8")
    syscall = KERNEL_SYSCALL.read_text(encoding="utf-8")

    caps: dict[str, int] = {}
    lines = ["// Generated from the live sources by thread-harness/run.py; do not edit."]
    for name in (
        "NR_THREAD_CREATE",
        "NR_THREAD_JOIN",
        "NR_THREAD_EXIT",
        "NR_THREAD_DETACH",
        "NR_TLS_SET",
        "NR_FUTEX_WAIT",
        "NR_FUTEX_WAKE",
    ):
        value, line = source_int(thread, name)
        caps[name] = value
        lines.append(f"const {name}: u64 = {value}; // kernel/src/userland/thread.rs:{line}")
    # Issue #66: memory limits the threads of a process, and no number does.
    if "MAX_THREADS" in thread:
        raise RuntimeError("the kernel has a maximum of threads again")
    policy = MMPOLICY.read_text(encoding="utf-8")
    # Nor of mappings (issue #94), which would limit the stacks.
    if "MAX_LIVE_VMAS" in policy:
        raise RuntimeError("mmpolicy has a maximum of mappings again")
    # The guard below each stack is the kernel's, and the fake has it too.
    if policy.count("pub const MAPPING_GUARD_BYTES: u64 = PAGE_SIZE;") != 1:
        raise RuntimeError("mmpolicy does not keep one page below each mapping")
    for name in ("NR_YIELD", "NR_MMAP", "NR_MUNMAP", "NR_CLOCK_MONOTONIC", "NR_CLOCK_SLEEP", "MAX_SLEEP_NS"):
        value, line = source_int(syscall, name)
        caps[name] = value
        # MAX_SLEEP_NS is pinned against the backends by run.py only; the
        # harness itself never reads it, so it stays out of caps.rs.
        if name != "MAX_SLEEP_NS":
            lines.append(f"const {name}: u64 = {value}; // kernel/src/userland/syscall.rs:{line}")

    expected = {
        "NR_THREAD_CREATE": 52,
        "NR_THREAD_JOIN": 53,
        "NR_THREAD_EXIT": 54,
        "NR_THREAD_DETACH": 93,
        "NR_TLS_SET": 55,
        "NR_FUTEX_WAIT": 56,
        "NR_FUTEX_WAKE": 57,
        "NR_YIELD": 2,
        "NR_MMAP": 31,
        "NR_MUNMAP": 32,
    }
    for name, value in expected.items():
        if caps[name] != value:
            raise RuntimeError(f"kernel {name} = {caps[name]}, expected {value} (D-15)")

    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "caps.rs").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(
        "THREAD_CAPS "
        + " ".join(f"{key.lower()}={value}" for key, value in caps.items()),
        flush=True,
    )
    return caps


def assert_pal_constants(caps: dict[str, int]) -> None:
    """The backends' own constants must equal the live sources, exactly once."""
    thread_source = THREAD_PAL.read_text(encoding="utf-8")
    futex_source = FUTEX_PAL.read_text(encoding="utf-8")
    seam_source = SEAM.read_text(encoding="utf-8")
    key_source = KEY_PAL.read_text(encoding="utf-8")

    expectations = {
        THREAD_PAL: [
            thread_source,
            [
                f"const NR_THREAD_CREATE: u64 = {caps['NR_THREAD_CREATE']};",
                f"const NR_THREAD_JOIN: u64 = {caps['NR_THREAD_JOIN']};",
                f"const NR_THREAD_EXIT: u64 = {caps['NR_THREAD_EXIT']};",
                f"const NR_THREAD_DETACH: u64 = {caps['NR_THREAD_DETACH']};",
                f"const NR_YIELD: u64 = {caps['NR_YIELD']};",
                f"const NR_MMAP: u64 = {caps['NR_MMAP']};",
                f"const NR_MUNMAP: u64 = {caps['NR_MUNMAP']};",
                f"const NR_CLOCK_MONOTONIC: u64 = {caps['NR_CLOCK_MONOTONIC']};",
                f"const NR_CLOCK_SLEEP: u64 = {caps['NR_CLOCK_SLEEP']};",
                "pub const DEFAULT_MIN_STACK_SIZE: usize = 64 * 1024;",
                "const TLS_BLOCK: usize = 4096;",
                "const MIN_STACK: usize = 4096;",
                "const ENOMEM: i32 = -12;",
                "const _: () = assert!(crate::sys::thread_local::key::KEY_TABLE_BYTES <= TLS_BLOCK);",
            ],
        ],
        KEY_PAL: [
            key_source,
            [
                f"const NR_TLS_SET: u64 = {caps['NR_TLS_SET']};",
                "const FIXED_KEYS: usize = 256;",
                "pub(crate) const KEY_TABLE_BYTES: usize = FIXED_KEYS * SLOT_BYTES;",
            ],
        ],
        FUTEX_PAL: [
            futex_source,
            [
                f"const NR_FUTEX_WAIT: u64 = {caps['NR_FUTEX_WAIT']};",
                f"const NR_FUTEX_WAKE: u64 = {caps['NR_FUTEX_WAKE']};",
                "const EAGAIN: i64 = -11;",
            ],
        ],
        SEAM: [
            seam_source,
            # The real `int 0x80` trampoline the harness cannot execute:
            # rdx carries the third argument, r10 the fourth.
            ['in("rdx") a3,', 'in("r10") a4,'],
        ],
    }
    for path, (source, declarations) in expectations.items():
        for declaration in declarations:
            if source.count(declaration) != 1:
                raise RuntimeError(
                    f"{path.name} does not contain exactly one live-source "
                    f"declaration {declaration!r}"
                )
    for source, name in ((thread_source, "MAX_SLEEP_NS"), (futex_source, "MAX_SLEEP_NS")):
        value, _ = source_int(source, name)
        if value != caps["MAX_SLEEP_NS"]:
            raise RuntimeError(f"{name} backend {value} != kernel {caps['MAX_SLEEP_NS']}")


def host_triple() -> str:
    result = run(["rustc", "-vV"], LOGS / "host.log")
    hosts = [
        line.removeprefix("host: ")
        for line in result.stdout.splitlines()
        if line.startswith("host: ")
    ]
    if len(hosts) != 1 or not hosts[0].strip():
        raise RuntimeError(f"cannot derive one rustc host triple: {result.stdout!r}")
    return hosts[0].strip()


def compile_command(binary: Path, host: str) -> list[str]:
    return [
        "rustc",
        "--edition=2024",
        "--test",
        "-D",
        "warnings",
        "--cfg",
        "reemplazo_harness",
        "--check-cfg=cfg(reemplazo_harness)",
        "--check-cfg=cfg(test)",
        "--target",
        host,
        "-o",
        str(binary.relative_to(STDPAL)),
        "thread-harness/harness.rs",
    ]


def replace_once(source: str, old: str, new: str) -> str:
    if source.count(old) != 1:
        raise RuntimeError(
            f"mutation anchor count {source.count(old)}, expected 1: {old!r}"
        )
    return source.replace(old, new, 1)


JOIN_WAIT_BLOCK = """            if fake.threads.get(&tid).is_some_and(|t| t.state == State::Running) {
                // Park until the target exits (row 53: the target itself is
                // the runnable sibling, so no no-progress refusal applies).
                fake.joining.push(tid);
                loop {
                    fake = CV.wait(fake).unwrap_or_else(std::sync::PoisonError::into_inner);
                    match fake.threads.get(&tid) {
                        Some(t) if t.state == State::Exited => break,
                        Some(_) => {}
                        None => return -1,
                    }
                }
                fake.joining.retain(|joined| *joined != tid);
            }
"""


def mutations(
    thread_source: str,
    futex_source: str,
    harness_source: str,
    key_source: str,
    nr_clock_monotonic: int,
) -> list[tuple[str, Path, str, str]]:
    """The sixteen mutations, each with its named witness test.

    Eleven mutate the generated backends (the `std` side), five mutate the
    fake kernel in `harness.rs` (the kernel-model side — in a host harness
    the model *is* the kernel, so packet 41's kernel-layer mutations land
    there).
    """
    # The defect the dynamic keys would bring: a value past the fixed table
    # is not stored where the thread reads it.
    chunk_value_is_lost = replace_once(
        key_source,
        "    unsafe { (*chunk).values[at].store(value as usize, Ordering::Relaxed) };",
        "    let _ = (chunk, at, value);",
    )
    skip_dtors = replace_once(
        thread_source,
        "    unsafe { crate::sys::thread_local::key::run_dtors() };\n",
        "    // Mutation: the TLS-destructor walk never runs.\n",
    )
    wake_skips_syscall = replace_once(
        futex_source,
        "    let result = unsafe { reemplazo_syscall(NR_FUTEX_WAKE, futex.as_ptr() as u64, 1) };",
        "    let result: i64 = { let _ = futex; 0 };",
    )
    wait_ignores_expected = replace_once(
        futex_source,
        "            reemplazo_syscall3(NR_FUTEX_WAIT, addr, u64::from(expected), timeout_ns)",
        "            reemplazo_syscall3(\n"
        "                NR_FUTEX_WAIT,\n"
        "                addr,\n"
        "                u64::from(futex.load(core::sync::atomic::Ordering::Relaxed)),\n"
        "                timeout_ns,\n"
        "            )",
    )
    # The defect that patch 0014 fixed: a clock reading passed as the timeout.
    wait_passes_a_clock_reading = replace_once(
        futex_source,
        "        let timeout_ns = (piece.as_nanos() as u64).max(1);\n",
        "        // SAFETY: `clock_monotonic` takes no pointer.\n"
        f"        let now = unsafe {{ reemplazo_syscall({nr_clock_monotonic}, 0, 0) }} as u64;\n"
        "        let timeout_ns = now + piece.as_nanos() as u64;\n",
    )
    join_returns_early = replace_once(harness_source, JOIN_WAIT_BLOCK, "")
    create_returns_zero = replace_once(harness_source, "            i64::from(tid)\n", "            0\n")
    join_skips_reap_once = replace_once(
        harness_source,
        "                Some(t) if t.reaped => return -1, // EINVAL: already reaped\n",
        "",
    )
    detached_stack_leaks = replace_once(
        thread_source,
        "            EINVAL => unsafe { stack.release() },\n",
        "            EINVAL => { let _ = stack; }\n",
    )
    running_stack_is_freed = replace_once(
        thread_source,
        "            0 => unsafe { keep(note) },\n",
        "            0 => unsafe { stack.release() },\n",
    )
    spawn_does_not_wait = replace_once(
        thread_source, "const ROOM_TRIES: u32 = 10;", "const ROOM_TRIES: u32 = 0;"
    )
    spawn_does_not_wait_for_a_stack = replace_once(
        thread_source, "when_there_is_room(mapped, i64::from(ENOMEM))", "mapped()"
    )
    stack_without_tls_block = replace_once(
        thread_source, "?.checked_add(TLS_BLOCK)?;", "?.max(MIN_STACK + TLS_BLOCK);"
    )
    joined_stack_leaks = replace_once(
        thread_source,
        "        unsafe { this.stack.release() };\n",
        "        let _ = this.stack;\n",
    )
    no_guard = replace_once(
        harness_source, "    const GUARD: usize = PAGE;\n", "    const GUARD: usize = 0;\n"
    )
    detached_keeps_its_place = replace_once(
        harness_source, "                t.reaped = t.detached;\n", ""
    )
    return [
        ("trampoline_skips_tls_dtors", THREAD_PAL, skip_dtors,
         "thread_exit_runs_registered_tls_dtors_and_thread_cleanup"),
        ("key_past_the_table_loses_its_value", KEY_PAL, chunk_value_is_lost,
         "keys_past_the_fixed_table_keep_their_values_per_thread"),
        ("futex_wake_skips_the_syscall", FUTEX_PAL, wake_skips_syscall,
         "futex_wake_wakes_one_waiter"),
        ("futex_wait_ignores_expected", FUTEX_PAL, wait_ignores_expected,
         "futex_wait_returns_immediately_when_the_value_differs"),
        ("futex_wait_passes_a_clock_reading", FUTEX_PAL, wait_passes_a_clock_reading,
         "futex_wait_timeout_does_not_grow_with_the_uptime"),
        ("join_returns_before_exit", HARNESS, join_returns_early,
         "thread_join_blocks_until_the_target_exits"),
        ("create_returns_zero_on_success", HARNESS, create_returns_zero,
         "thread_new_spawns_the_entry_and_records_the_contract"),
        ("join_skips_the_reap_once_check", HARNESS, join_skips_reap_once,
         "thread_join_refuses_a_second_join_and_self_join"),
        ("detached_stack_is_never_freed", THREAD_PAL, detached_stack_leaks,
         "detached_threads_give_back_their_place_and_their_stack"),
        ("running_detached_stack_is_freed", THREAD_PAL, running_stack_is_freed,
         "a_running_detached_thread_keeps_its_stack_and_its_place"),
        ("spawn_does_not_wait_for_a_place", THREAD_PAL, spawn_does_not_wait,
         "a_scope_without_joins_can_be_repeated"),
        ("spawn_does_not_wait_for_a_stack", THREAD_PAL, spawn_does_not_wait_for_a_stack,
         "a_spawn_waits_for_the_stack_of_a_detached_thread"),
        ("stack_has_no_place_for_its_tls_block", THREAD_PAL, stack_without_tls_block,
         "nothing_is_mapped_below_a_stack"),
        ("joined_stack_is_never_freed", THREAD_PAL, joined_stack_leaks,
         "stacks_of_ended_threads_are_used_again"),
        ("kernel_leaves_no_guard", HARNESS, no_guard,
         "nothing_is_mapped_below_a_stack"),
        ("detached_thread_keeps_its_place", HARNESS, detached_keeps_its_place,
         "thread_detach_contract"),
    ]


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    prepared = run(["./prepare-sysroot.sh"], LOGS / "prepare.log")
    expected_library = (STDPAL / "target/stdpal/rust-src/library").resolve()
    if Path(prepared.stdout.strip()).resolve() != expected_library:
        raise RuntimeError(f"preparer returned unexpected path: {prepared.stdout!r}")
    for pal in (THREAD_PAL, FUTEX_PAL, SEAM):
        if not pal.is_file():
            raise RuntimeError(f"generated source is missing: {pal}")
    host = host_triple()
    caps = generate_caps()
    assert_pal_constants(caps)

    original_thread = THREAD_PAL.read_text(encoding="utf-8")
    original_futex = FUTEX_PAL.read_text(encoding="utf-8")
    original_harness = HARNESS.read_text(encoding="utf-8")
    original_key = KEY_PAL.read_text(encoding="utf-8")
    mutation_cases = mutations(
        original_thread,
        original_futex,
        original_harness,
        original_key,
        caps["NR_CLOCK_MONOTONIC"],
    )
    try:
        binary = OUT / "thread-harness"
        compile_result = run(compile_command(binary, host), LOGS / "compile.log")
        print(
            "COMPILE exit="
            f"{compile_result.returncode} command={shlex.join(compile_command(binary, host))}"
        )
        main_result = run(
            [str(binary), "--test-threads=1", "--nocapture"],
            LOGS / "tests.log",
        )
        print(main_result.stdout, end="", flush=True)
        if EXPECTED_TESTS not in main_result.stdout:
            raise RuntimeError(
                f"main harness did not run exactly 28 passing tests; see {LOGS / 'tests.log'}"
            )

        for name, path, mutated, test_name in mutation_cases:
            path.write_text(mutated, encoding="utf-8")
            mutant_binary = OUT / f"mutant-{name}"
            run(
                compile_command(mutant_binary, host),
                LOGS / f"mutation-{name}-compile.log",
            )
            result = run(
                [str(mutant_binary), "--exact", test_name, "--nocapture", "--test-threads=1"],
                LOGS / f"mutation-{name}.log",
                expected=None,
                timeout=120,
            )
            if result.returncode == 0:
                raise RuntimeError(f"mutation {name} survived: harness exited 0")
            if test_name not in result.stdout:
                raise RuntimeError(
                    f"mutation {name} failed without executing its intended probe "
                    f"{test_name}; see {LOGS / f'mutation-{name}.log'}"
                )
            print(
                f"MUTATION name={name} intended_test={test_name} "
                f"exit={result.returncode} SURVIVORS=0",
                flush=True,
            )
    finally:
        THREAD_PAL.write_text(original_thread, encoding="utf-8")
        FUTEX_PAL.write_text(original_futex, encoding="utf-8")
        HARNESS.write_text(original_harness, encoding="utf-8")
        KEY_PAL.write_text(original_key, encoding="utf-8")

    if THREAD_PAL.read_text(encoding="utf-8") != original_thread:
        raise RuntimeError("thread PAL was not restored after the mutation sweep")
    if FUTEX_PAL.read_text(encoding="utf-8") != original_futex:
        raise RuntimeError("futex PAL was not restored after the mutation sweep")
    if HARNESS.read_text(encoding="utf-8") != original_harness:
        raise RuntimeError("harness was not restored after the mutation sweep")
    if KEY_PAL.read_text(encoding="utf-8") != original_key:
        raise RuntimeError("key PAL was not restored after the mutation sweep")
    print(
        f"THREAD_HARNESS_OK tests=28 mutations={len(mutation_cases)} survivors=0"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"THREAD_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
