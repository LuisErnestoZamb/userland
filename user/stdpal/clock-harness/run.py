#!/usr/bin/env python3
"""Compile and prove the exact generated Reemplazo std clock backends.

Run from user/stdpal/ with:

    python3 clock-harness/run.py

The generated rust-src tree and all binaries/logs stay under target/. The
tracked patches and this harness are never edited by the mutation sweep.

Gates (packet 35 §9.1/§9.3): the six-patch series prepares, the two
backends compile with `-D warnings`, 9 tests pass, and each of the five
required mutations turns the suite red for its named witness. The syscall
numbers and the sleep cap are re-read from the kernel source on every run
and pinned against the backends' own constants, so a drift on either side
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
# D-56 split: kernel/ lives in the sibling kernel repository. The clock
# numbers are the kernel's ABI, so they are read there.
KERNEL_REPO = Path(os.environ.get("REEMPLAZO_KERNEL_REPO") or (REPO.parent / "reemplazo"))
KERNEL_SYSCALL = KERNEL_REPO / "kernel/src/userland/syscall.rs"
OUT = STDPAL / "target" / "clock-harness"
LOGS = OUT / "logs"
TIME_PAL = STDPAL / "target/stdpal/rust-src/library/std/src/sys/time/reemplazo.rs"
THREAD_PAL = STDPAL / "target/stdpal/rust-src/library/std/src/sys/thread/reemplazo.rs"

EXPECTED_TESTS = "test result: ok. 9 passed;"


def run(
    command: list[str],
    log: Path,
    expected: int | None = 0,
    timeout: int = 300,
) -> subprocess.CompletedProcess[str]:
    """Run a command with separated streams (a lesson from alloc run.py's
    N3: merged stderr has poisoned strict parsers before) and a wall-clock
    bound so a runaway loop goes red instead of hanging."""
    printable = shlex.join(command)
    try:
        result = subprocess.run(
            command,
            cwd=STDPAL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env={
                key: value
                for key, value in os.environ.items()
                if key != "CLOCK_HARNESS_CASE"
            },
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


def source_constant(source: str, name: str) -> tuple[int, int]:
    match = re.search(
        rf"^\s*(?:pub\s+)?const\s+{re.escape(name)}\s*:\s*(?:usize|u64|i64)\s*=\s*([0-9_]+)\s*;",
        source,
        flags=re.MULTILINE,
    )
    if match is None:
        raise RuntimeError(f"cannot re-read integer constant {name}")
    return int(match.group(1).replace("_", ""), 10), source.count("\n", 0, match.start()) + 1


def generate_caps() -> dict[str, int]:
    """Re-read the live clock ABI from the kernel source (read-only)."""
    syscall = KERNEL_SYSCALL.read_text(encoding="utf-8")
    monotonic, monotonic_line = source_constant(syscall, "NR_CLOCK_MONOTONIC")
    realtime, realtime_line = source_constant(syscall, "NR_CLOCK_REALTIME")
    sleep_nr, sleep_line = source_constant(syscall, "NR_CLOCK_SLEEP")
    max_sleep, max_sleep_line = source_constant(syscall, "MAX_SLEEP_NS")
    if (monotonic, realtime, sleep_nr) != (42, 43, 44):
        raise RuntimeError(
            "kernel clock numbers drifted from D-15's 42/43/44: "
            f"{monotonic}/{realtime}/{sleep_nr}"
        )
    lines = [
        "// Generated from the live kernel tree by clock-harness/run.py; do not edit.",
        f"const NR_CLOCK_MONOTONIC: u64 = {monotonic}; // kernel/src/userland/syscall.rs:{monotonic_line}",
        f"const NR_CLOCK_REALTIME: u64 = {realtime}; // kernel/src/userland/syscall.rs:{realtime_line}",
        f"const NR_CLOCK_SLEEP: u64 = {sleep_nr}; // kernel/src/userland/syscall.rs:{sleep_line}",
        f"const MAX_SLEEP_NS: i64 = {max_sleep}; // kernel/src/userland/syscall.rs:{max_sleep_line}",
        "",
    ]
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "caps.rs").write_text("\n".join(lines), encoding="utf-8")
    print(
        "CLOCK_CAPS "
        + " ".join(
            f"{name.lower()}={value}"
            for name, value in {
                "NR_CLOCK_MONOTONIC": monotonic,
                "NR_CLOCK_REALTIME": realtime,
                "NR_CLOCK_SLEEP": sleep_nr,
                "MAX_SLEEP_NS": max_sleep,
            }.items()
        ),
        flush=True,
    )
    return {
        "NR_CLOCK_MONOTONIC": monotonic,
        "NR_CLOCK_REALTIME": realtime,
        "NR_CLOCK_SLEEP": sleep_nr,
        "MAX_SLEEP_NS": max_sleep,
    }


def assert_pal_constants(caps: dict[str, int]) -> None:
    """The backends' own constants must equal the kernel's, exactly once."""
    expectations = {
        TIME_PAL: [
            f"const NR_CLOCK_MONOTONIC: u64 = {caps['NR_CLOCK_MONOTONIC']};",
            f"const NR_CLOCK_REALTIME: u64 = {caps['NR_CLOCK_REALTIME']};",
        ],
        THREAD_PAL: [
            f"const NR_CLOCK_MONOTONIC: u64 = {caps['NR_CLOCK_MONOTONIC']};",
            f"const NR_CLOCK_SLEEP: u64 = {caps['NR_CLOCK_SLEEP']};",
        ],
    }
    for path, declarations in expectations.items():
        source = path.read_text(encoding="utf-8")
        for declaration in declarations:
            if source.count(declaration) != 1:
                raise RuntimeError(
                    f"{path.name} does not contain exactly one live-tree "
                    f"declaration {declaration!r}"
                )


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
        "clock-harness/harness.rs",
    ]


def replace_once(source: str, old: str, new: str) -> str:
    if source.count(old) != 1:
        raise RuntimeError(
            f"mutation anchor count is {source.count(old)}, expected 1: {old!r}"
        )
    return source.replace(old, new, 1)


def mutations(
    time_source: str, thread_source: str
) -> list[tuple[str, Path, str, str]]:
    """The five mutations of packet 35 §9.3, each with its named witness."""
    fabricate_zero = replace_once(
        time_source,
        "        crate::process::abort();\n    }\n    result as u64",
        "        return 0;\n    }\n    result as u64",
    )
    swap_numbers = replace_once(
        time_source,
        "const NR_CLOCK_MONOTONIC: u64 = 42;\nconst NR_CLOCK_REALTIME: u64 = 43;",
        "const NR_CLOCK_MONOTONIC: u64 = 43;\nconst NR_CLOCK_REALTIME: u64 = 42;",
    )
    # The mutant must keep `base` read (the harness compiles with
    # -D warnings): the span anchor drops the base from the deadline while
    # binding it to `_`, so the deadline becomes relative to zero.
    relative_deadline = replace_once(
        thread_source,
        "        let base = monotonic_ns();\n"
        "        // Checked add: on overflow (base ~292 years) there is no representable\n"
        "        // deadline, and an errno channel does not exist upstream — abort.\n"
        "        let Some(deadline) = base.checked_add(piece.as_nanos() as u64) else {",
        "        let base = monotonic_ns();\n"
        "        // Mutation: drop the base — a relative deadline, not an absolute one.\n"
        "        let _ = base;\n"
        "        let Some(deadline) = Some(piece.as_nanos() as u64) else {",
    )
    # Dropping the chunking outright would leave MAX_SLEEP_NS unused and the
    # mutant would fail to compile under -D warnings; this equivalent form
    # makes piece == remaining for every duration while keeping the constant
    # referenced, so a 150 s sleep becomes ONE over-cap deadline.
    drop_chunking = replace_once(
        thread_source,
        "let piece = remaining.min(Duration::from_nanos(MAX_SLEEP_NS));",
        "let piece = remaining.min(Duration::from_nanos(MAX_SLEEP_NS).max(remaining));",
    )
    zero_sleeps = replace_once(
        thread_source,
        "let mut remaining = dur;",
        "let mut remaining = if dur == Duration::ZERO {\n"
        "        Duration::from_nanos(1)\n"
        "    } else {\n"
        "        dur\n"
        "    };",
    )
    return [
        (
            "fabricate_zero_on_errno",
            TIME_PAL,
            fabricate_zero,
            "clock_failures_abort_without_unwind",
        ),
        (
            "swap_clock_numbers",
            TIME_PAL,
            swap_numbers,
            "instant_now_reads_the_monotonic_clock",
        ),
        (
            "relative_deadline",
            THREAD_PAL,
            relative_deadline,
            "sleep_uses_absolute_deadlines",
        ),
        (
            "drop_chunking",
            THREAD_PAL,
            drop_chunking,
            "sleep_chunks_at_the_sixty_second_cap",
        ),
        (
            "sleep_zero_issues_syscall",
            THREAD_PAL,
            zero_sleeps,
            "sleep_zero_issues_no_syscall",
        ),
    ]


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    prepared = run(["./prepare-sysroot.sh"], LOGS / "prepare.log")
    expected_library = (STDPAL / "target/stdpal/rust-src/library").resolve()
    if Path(prepared.stdout.strip()).resolve() != expected_library:
        raise RuntimeError(f"preparer returned unexpected path: {prepared.stdout!r}")
    for pal in (TIME_PAL, THREAD_PAL):
        if not pal.is_file():
            raise RuntimeError(f"generated PAL is missing: {pal}")
    host = host_triple()
    caps = generate_caps()
    assert_pal_constants(caps)

    original_time = TIME_PAL.read_text(encoding="utf-8")
    original_thread = THREAD_PAL.read_text(encoding="utf-8")
    mutation_cases = mutations(original_time, original_thread)
    try:
        binary = OUT / "clock-harness"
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
                f"main harness did not run exactly 9 passing tests; see {LOGS / 'tests.log'}"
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
        TIME_PAL.write_text(original_time, encoding="utf-8")
        THREAD_PAL.write_text(original_thread, encoding="utf-8")

    if TIME_PAL.read_text(encoding="utf-8") != original_time:
        raise RuntimeError("time PAL was not restored after the mutation sweep")
    if THREAD_PAL.read_text(encoding="utf-8") != original_thread:
        raise RuntimeError("thread PAL was not restored after the mutation sweep")
    print(
        f"CLOCK_HARNESS_OK tests=9 mutations={len(mutation_cases)} survivors=0"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"CLOCK_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
