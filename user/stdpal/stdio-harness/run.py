#!/usr/bin/env python3
"""Compile and prove the exact generated Reemplazo stdio backend and TLS walk.

Run from user/stdpal/ with:

    python3 stdio-harness/run.py

The generated rust-src tree and all binaries/logs stay under target/. The
tracked patches and this harness are never edited by the mutation sweep.

Gates: the patch series prepares, the harness compiles with
`-D warnings`, 16 tests pass, and each of the ten required mutations turns
the suite red for its named witness. The console numbers, the kernel's write
cap and std's buffer size are re-read from the live sources on every run and
pinned against the backends' own constants, so a drift on either side fails
closed; the seam's `in("rdx") a3` line (the real trampoline the harness
cannot execute) is source-pinned the same way.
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
# D-56 split: kernel/ lives in the sibling kernel repository. The console
# numbers are the kernel's ABI, so they are read there.
KERNEL_REPO = Path(os.environ.get("REEMPLAZO_KERNEL_REPO") or (REPO.parent / "reemplazo"))
KERNEL_SYSCALL = KERNEL_REPO / "kernel/src/userland/syscall.rs"
KERNEL_CONSOLE = KERNEL_REPO / "kernel/src/userland/console.rs"
KERNEL_USERPTR = KERNEL_REPO / "kernel/src/userland/userptr.rs"
OUT = STDPAL / "target" / "stdio-harness"
LOGS = OUT / "logs"
TREE = STDPAL / "target/stdpal/rust-src/library"
STDIO_PAL = TREE / "std/src/sys/stdio/reemplazo.rs"
SEAM = TREE / "std/src/sys/reemplazo.rs"
EXIT_PAL = TREE / "std/src/sys/exit.rs"
KEY_PAL = TREE / "std/src/sys/thread_local/key/reemplazo.rs"
ALLOC_READ = TREE / "alloc/src/io/read.rs"
HARNESS_SYS = STDPAL / "stdio-harness/sys.rs"

EXPECTED_TESTS = "test result: ok. 16 passed;"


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


def source_expr(source: str, name: str) -> tuple[int, int]:
    """Read a constant written as a product/expression (`64 * 1024`)."""
    match = re.search(
        rf"^\s*(?:pub\s+)?const\s+{re.escape(name)}\s*:\s*(?:usize|u64|i64)\s*=\s*"
        r"([0-9_]+(?:\s*\*\s*[0-9_]+)*)\s*;",
        source,
        flags=re.MULTILINE,
    )
    if match is None:
        raise RuntimeError(f"cannot re-read expression constant {name}")
    value = 1
    for factor in match.group(1).split("*"):
        value *= int(factor.replace("_", ""), 10)
    return value, source.count("\n", 0, match.start()) + 1


def generate_caps() -> dict[str, int]:
    """Re-read the live console ABI from the kernel and std sources (read-only)."""
    syscall = KERNEL_SYSCALL.read_text(encoding="utf-8")
    console = KERNEL_CONSOLE.read_text(encoding="utf-8")
    userptr = KERNEL_USERPTR.read_text(encoding="utf-8")
    alloc_read = ALLOC_READ.read_text(encoding="utf-8")

    nr_write, nr_write_line = source_int(syscall, "NR_WRITE")
    nr_exit, nr_exit_line = source_int(syscall, "NR_EXIT")
    nr_read, nr_read_line = source_int(console, "NR_READ")
    max_io, max_io_line = source_expr(userptr, "MAX_IO_LEN")
    buf_match = re.search(
        r"DEFAULT_BUF_SIZE[\s\S]{0,240}?_ =>\s*([0-9_]+(?:\s*\*\s*[0-9_]+)?)\s*,",
        alloc_read,
    )
    if buf_match is None:
        raise RuntimeError("cannot re-read DEFAULT_BUF_SIZE from alloc/src/io/read.rs")
    default_buf = 1
    for factor in buf_match.group(1).split("*"):
        default_buf *= int(factor.replace("_", ""), 10)
    buf_line = alloc_read.count("\n", 0, buf_match.start()) + 1

    if (nr_write, nr_read, nr_exit) != (0, 4, 1):
        raise RuntimeError(
            "kernel console numbers drifted from the ABI: "
            f"write={nr_write} read={nr_read} exit={nr_exit}"
        )
    lines = [
        "// Generated from the live sources by stdio-harness/run.py; do not edit.",
        f"const NR_WRITE: u64 = {nr_write}; // kernel/src/userland/syscall.rs:{nr_write_line}",
        f"const NR_READ: u64 = {nr_read}; // kernel/src/userland/console.rs:{nr_read_line}",
        f"const NR_EXIT: u64 = {nr_exit}; // kernel/src/userland/syscall.rs:{nr_exit_line}",
        f"const MAX_IO_LEN: usize = {max_io}; // kernel/src/userland/userptr.rs:{max_io_line}",
        f"const DEFAULT_BUF_SIZE: usize = {default_buf}; // library/alloc/src/io/read.rs:{buf_line}",
        "",
    ]
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "caps.rs").write_text("\n".join(lines), encoding="utf-8")
    print(
        "STDIO_CAPS "
        + " ".join(
            f"{key.lower()}={value}"
            for key, value in {
                "NR_WRITE": nr_write,
                "NR_READ": nr_read,
                "NR_EXIT": nr_exit,
                "MAX_IO_LEN": max_io,
                "DEFAULT_BUF_SIZE": default_buf,
            }.items()
        ),
        flush=True,
    )
    return {
        "NR_WRITE": nr_write,
        "NR_READ": nr_read,
        "NR_EXIT": nr_exit,
        "MAX_IO_LEN": max_io,
        "DEFAULT_BUF_SIZE": default_buf,
    }


def assert_pal_constants(caps: dict[str, int]) -> None:
    """The backends' own constants must equal the live sources, exactly once."""
    stdio_source = STDIO_PAL.read_text(encoding="utf-8")
    exit_source = EXIT_PAL.read_text(encoding="utf-8")
    key_source = KEY_PAL.read_text(encoding="utf-8")
    seam_source = SEAM.read_text(encoding="utf-8")
    harness_source = HARNESS_SYS.read_text(encoding="utf-8")

    expectations = {
        STDIO_PAL: [
            stdio_source,
            [
                f"const NR_WRITE: u64 = {caps['NR_WRITE']};",
                f"const NR_READ: u64 = {caps['NR_READ']};",
                "pub const STDIN_BUF_SIZE: usize = crate::sys::io::DEFAULT_BUF_SIZE;",
            ],
        ],
        EXIT_PAL: [
            exit_source,
            [f"const NR_EXIT: u64 = {caps['NR_EXIT']};"],
        ],
        KEY_PAL: [
            key_source,
            ["const MAX_DTOR_ROUNDS: usize = 5;"],
        ],
        SEAM: [
            seam_source,
            # The real `int 0x80` trampoline the harness cannot execute:
            # rdx must carry the third argument.
            ['in("rdx") a3,'],
        ],
        HARNESS_SYS: [
            harness_source,
            [f"pub const DEFAULT_BUF_SIZE: usize = {caps['DEFAULT_BUF_SIZE']};"],
        ],
    }
    for path, (source, declarations) in expectations.items():
        for declaration in declarations:
            if source.count(declaration) != 1:
                raise RuntimeError(
                    f"{path.name} does not contain exactly one live-source "
                    f"declaration {declaration!r}"
                )
    backend_io, _ = source_expr(stdio_source, "MAX_IO_LEN")
    if backend_io != caps["MAX_IO_LEN"]:
        raise RuntimeError(
            f"stdio backend MAX_IO_LEN {backend_io} != kernel {caps['MAX_IO_LEN']}"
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
        "stdio-harness/harness.rs",
    ]


def replace_once(source: str, old: str, new: str) -> str:
    if source.count(old) != 1:
        raise RuntimeError(
            f"mutation anchor count {source.count(old)}, expected 1: {old!r}"
        )
    return source.replace(old, new, 1)


def mutations(
    stdio_source: str, seam_source: str, key_source: str
) -> list[tuple[str, Path, str, str]]:
    """The ten mutations, each with its named witness test."""
    fd_misroute = replace_once(
        stdio_source,
        "const STDOUT_FD: u64 = 1;",
        "const STDOUT_FD: u64 = 2;",
    )
    no_chunking = replace_once(
        stdio_source,
        "        let end = written.saturating_add(MAX_IO_LEN).min(buf.len());",
        "        let end = buf.len().min(written.saturating_add(MAX_IO_LEN).max(buf.len()));",
    )
    read_fd = replace_once(
        stdio_source,
        "const STDIN_FD: u64 = 0;",
        "const STDIN_FD: u64 = 1;",
    )
    read_not_cut = replace_once(
        stdio_source,
        "        let length = buf.len().min(MAX_IO_LEN);",
        "        let length = buf.len();",
    )
    errno_swallowed = replace_once(
        stdio_source,
        "        if result < 0 {\n"
        "            return Err(write_error(result));\n"
        "        }",
        "        if result < 0 {\n"
        "            let _ = write_error(result);\n"
        "        }",
    )
    broken_pipe_is_an_errno = replace_once(
        stdio_source,
        "return Err(write_error(result));",
        "let _ = write_error;\n"
        "            return Err(io::Error::from_raw_os_error(result as i32));",
    )
    seam_drops_length = replace_once(
        seam_source,
        "    unsafe { reemplazo_harness_syscall(nr, a1, a2, a3, 0) }",
        "    let _ = a3;\n    unsafe { reemplazo_harness_syscall(nr, a1, a2, 0, 0) }",
    )
    walk_skips_dtors = replace_once(
        key_source,
        "            unsafe { dtor(value) };",
        "            let _ = dtor;",
    )
    walk_single_round = replace_once(
        key_source,
        "    for _ in 0..MAX_DTOR_ROUNDS {",
        "    for _ in 0..MAX_DTOR_ROUNDS.min(1) {",
    )
    walk_ignores_null = replace_once(
        key_source,
        "            if value.is_null() {\n"
        "                continue;\n"
        "            }",
        "            // Mutation: a null value is handed to its destructor.\n",
    )
    return [
        ("stdio_write_fd_misroute", STDIO_PAL, fd_misroute,
         "write_stdout_forwards_fd1_and_length"),
        ("seam_drops_length_register", SEAM, seam_drops_length,
         "write_stdout_forwards_fd1_and_length"),
        ("stdio_no_chunking", STDIO_PAL, no_chunking,
         "write_splits_at_the_kernel_cap"),
        ("stdio_read_fd_misroute", STDIO_PAL, read_fd,
         "read_uses_fd0_and_returns_queue_bytes"),
        ("stdio_read_not_cut", STDIO_PAL, read_not_cut,
         "read_into_a_buffer_over_the_kernel_cap"),
        ("stdio_errno_swallowed", STDIO_PAL, errno_swallowed,
         "write_maps_kernel_errno"),
        ("stdio_broken_pipe_is_an_errno", STDIO_PAL, broken_pipe_is_an_errno,
         "write_without_a_reader_is_a_broken_pipe"),
        ("tls_walk_skips_dtors", KEY_PAL, walk_skips_dtors,
         "walk_runs_registered_dtors_once_and_clears_slots"),
        ("tls_walk_single_round", KEY_PAL, walk_single_round,
         "walk_fires_runtime_cleanup_after_value_dtors"),
        ("tls_walk_ignores_null_values", KEY_PAL, walk_ignores_null,
         "walk_skips_null_values_and_dtorless_slots"),
    ]


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    prepared = run(["./prepare-sysroot.sh"], LOGS / "prepare.log")
    expected_library = (STDPAL / "target/stdpal/rust-src/library").resolve()
    if Path(prepared.stdout.strip()).resolve() != expected_library:
        raise RuntimeError(f"preparer returned unexpected path: {prepared.stdout!r}")
    for pal in (STDIO_PAL, SEAM, EXIT_PAL, KEY_PAL, ALLOC_READ):
        if not pal.is_file():
            raise RuntimeError(f"generated source is missing: {pal}")
    host = host_triple()
    caps = generate_caps()
    assert_pal_constants(caps)

    original_stdio = STDIO_PAL.read_text(encoding="utf-8")
    original_seam = SEAM.read_text(encoding="utf-8")
    original_key = KEY_PAL.read_text(encoding="utf-8")
    mutation_cases = mutations(original_stdio, original_seam, original_key)
    try:
        binary = OUT / "stdio-harness"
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
                f"main harness did not run exactly 14 passing tests; see {LOGS / 'tests.log'}"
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
        STDIO_PAL.write_text(original_stdio, encoding="utf-8")
        SEAM.write_text(original_seam, encoding="utf-8")
        KEY_PAL.write_text(original_key, encoding="utf-8")

    if STDIO_PAL.read_text(encoding="utf-8") != original_stdio:
        raise RuntimeError("stdio PAL was not restored after the mutation sweep")
    if SEAM.read_text(encoding="utf-8") != original_seam:
        raise RuntimeError("seam was not restored after the mutation sweep")
    if KEY_PAL.read_text(encoding="utf-8") != original_key:
        raise RuntimeError("key PAL was not restored after the mutation sweep")
    print(
        f"STDIO_HARNESS_OK tests=16 mutations={len(mutation_cases)} survivors=0"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"STDIO_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
