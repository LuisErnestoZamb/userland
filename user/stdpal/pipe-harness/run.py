#!/usr/bin/env python3
"""Compile and prove the exact generated pipe backend (patches 0019 to 0021,
0034 and 0035).

Run from user/stdpal/ with:

    python3 pipe-harness/run.py

The syscall numbers, the errnos and the sizes are re-read from the kernel
sources on every run and pinned against the backend's own constants, so a drift
fails closed. Each mutation of the generated files must turn its named test red;
they are restored after them.
"""

from __future__ import annotations

import os
from pathlib import Path
import re
import subprocess
import sys

STDPAL = Path(__file__).resolve().parent.parent
KERNEL_REPO = Path(
    os.environ.get("REEMPLAZO_KERNEL_REPO") or (STDPAL.parent.parent.parent / "reemplazo")
)
OUT = STDPAL / "target" / "pipe-harness"
SYS = STDPAL / "target/stdpal/rust-src/library/std/src/sys"
BACKEND = SYS / "pipe/reemplazo.rs"
WAIT = SYS / "pipe/reemplazo_wait.rs"
STDIO = SYS / "stdio/reemplazo.rs"
TOOLCHAIN = "nightly-2026-11-20"
TESTS = 18

# Name, file, its text, the replacement, and the test that must fail.
MUTATIONS = [
    ("empty_is_the_end", WAIT,
     "    let start = Instant::now();", "    return Ok(0);\n    #[allow(unreachable_code)]\n    let start = Instant::now();",
     "a_read_waits_for_the_writer_asleep"),
    ("wait_never_sleeps", WAIT,
     "        thread::sleep(PAUSE);", "        thread::yield_now();",
     "a_read_waits_for_the_writer_asleep"),
    ("wait_has_no_limit", WAIT,
     "        if start.elapsed() >= LIMIT {", "        if start.elapsed() == Duration::MAX {",
     "a_wait_without_an_answer_ends_in_an_error"),
    ("broken_pipe_is_a_refusal", WAIT,
     "    if errno == EPERM {", "    if errno == 1 {",
     "a_write_without_a_reader_is_a_broken_pipe"),
    ("printing_gives_the_errno", STDIO,
     "return Err(write_error(result));",
     "let _ = write_error;\n            return Err(io::Error::from_raw_os_error(result as i32));",
     "printing_without_a_reader_is_a_broken_pipe"),
    ("only_one_pipe_is_asked", BACKEND,
     "for index in [turn, 1 - turn] {", "for index in [turn, turn] {",
     "two_full_pipes_are_read_at_once"),
    ("one_end_is_both", BACKEND,
     "            Ok(0) => pipes[from] = None,", "            Ok(0) => pipes = [None, None],",
     "the_end_of_one_pipe_is_not_the_end_of_the_other"),
    ("ends_are_not_closed", BACKEND,
     "        unsafe { reemplazo_syscall(NR_CLOSE, self.fd, 0) };\n", "",
     "only_memory_limits_the_number_of_pipes"),
    ("a_clone_closes_the_end", BACKEND,
     "        Ok(Pipe { descriptor: self.descriptor.clone() })",
     "        Ok(Pipe { descriptor: Arc::new(Descriptor { fd: self.fd() }) })",
     "an_end_is_open_until_its_last_clone_is_dropped"),
    ("long_buffers_are_not_cut", BACKEND,
     "const MAX_IO_LEN: usize = 64 * 1024;", "const MAX_IO_LEN: usize = 65 * 1024;",
     "a_buffer_over_the_kernels_limit_is_cut"),
    ("printing_does_not_wait", STDIO,
     "if written == 0 { until_ready(ask)? } else { ask() }", "ask()",
     "printing_to_a_full_pipe_waits_for_the_reader"),
    ("a_short_print_is_an_error", STDIO,
     "        if result < 0 && written > 0 {", "        if result < 0 && written == usize::MAX {",
     "a_short_print_gives_its_count_without_waiting"),
    ("the_input_does_not_wait", STDIO,
     "        let result = until_ready(|| unsafe {", "        let result = Ok::<_, io::Error>(unsafe {",
     "the_input_waits_for_the_writer"),
]


def constant(source: str, name: str) -> int:
    match = re.search(
        rf"^\s*(?:pub(?:\([a-z]+\))?\s+)?const\s+{name}\s*:\s*\w+\s*=\s*(-?[0-9_]+)\s*;",
        source,
        flags=re.MULTILINE,
    )
    if match is None:
        raise RuntimeError(f"cannot re-read constant {name}")
    return int(match.group(1).replace("_", ""))


def pin_constants(backend: str, wait: str) -> None:
    userland = KERNEL_REPO / "kernel/src/userland"
    pipe = (userland / "pipe.rs").read_text(encoding="utf-8")
    files = (userland / "fs.rs").read_text(encoding="utf-8")
    calls = (userland / "syscall.rs").read_text(encoding="utf-8")
    harness = (STDPAL / "pipe-harness/harness.rs").read_text(encoding="utf-8")
    for source, name in (
        (pipe, "NR_PIPE_CREATE"),
        (files, "NR_CLOSE"), (files, "NR_READ"), (files, "NR_WRITE"),
    ):
        if constant(source, name) != constant(backend, name):
            raise RuntimeError(f"{name} differs from the kernel's")
    for source, name in ((pipe, "EAGAIN"), (calls, "EPERM")):
        if constant(source, name) != constant(wait, name):
            raise RuntimeError(f"{name} differs from the kernel's")
    if constant(calls, "ENOMEM") != constant(harness, "ENOMEM"):
        raise RuntimeError("the harness's ENOMEM differs from the kernel's")
    # The fake kernel's pipes have the least and the largest size of the real ones
    # (issue #92), and no fixed number.
    table = (KERNEL_REPO / "fdtable/src/pipes.rs").read_text(encoding="utf-8")
    for name in ("MIN_CAPACITY", "MAX_CAPACITY"):
        if constant(table, name) != constant(harness, name):
            raise RuntimeError(f"the harness's {name} differs from the kernel's")
    if "PIPE_CAP" in table or "let capacity = capacity(memory.available());" not in table:
        raise RuntimeError("the kernel's pipes do not get their size from the memory")
    if "return ENOMEM;" not in pipe or "MAX_PIPES" in pipe + table:
        raise RuntimeError("the kernel's pipes have another limit than the memory")
    limit = "const MAX_IO_LEN: usize = 64 * 1024;"
    if limit not in backend or limit not in (userland / "userptr.rs").read_text(
        encoding="utf-8"
    ):
        raise RuntimeError("MAX_IO_LEN differs from the kernel's")


def run(command: list[str], fails: bool = False) -> str:
    result = subprocess.run(
        command, cwd=STDPAL, capture_output=True, text=True, timeout=600, check=False
    )
    if (result.returncode != 0) != fails:
        print(result.stdout, result.stderr, file=sys.stderr)
        raise RuntimeError(f"{' '.join(command)} exited {result.returncode}")
    return result.stdout


def compile_harness(name: str) -> str:
    binary = OUT / name
    run([
        "rustc", f"+{TOOLCHAIN}", "--edition=2024", "--test", "-D", "warnings",
        "--cfg", "reemplazo_harness", "--check-cfg=cfg(reemplazo_harness)",
        "--check-cfg=cfg(test)",
        "-o", str(binary), "pipe-harness/harness.rs",
    ])
    return str(binary)


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    run(["./prepare-sysroot.sh"])
    originals = {path: path.read_text(encoding="utf-8") for path in (BACKEND, WAIT, STDIO)}
    pin_constants(originals[BACKEND], originals[WAIT])
    tests = run([compile_harness("pipe-harness")])
    print(tests, end="")
    if f"test result: ok. {TESTS} passed;" not in tests:
        raise RuntimeError(f"the harness did not run exactly {TESTS} passing tests")
    try:
        for name, path, old, new, test in MUTATIONS:
            original = originals[path]
            if original.count(old) != 1:
                raise RuntimeError(f"mutation {name}: {original.count(old)} anchors")
            path.write_text(original.replace(old, new), encoding="utf-8")
            mutant = compile_harness(f"mutant-{name}")
            red = run([mutant, "--exact", test], fails=True)
            if f"test {test} ... FAILED" not in red:
                raise RuntimeError(f"mutation {name} did not fail {test}")
            path.write_text(original, encoding="utf-8")
            print(f"MUTATION name={name} intended_test={test} SURVIVORS=0")
    finally:
        for path, original in originals.items():
            path.write_text(original, encoding="utf-8")
    print(f"PIPE_HARNESS_OK tests={TESTS} mutations={len(MUTATIONS)} survivors=0")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"PIPE_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
