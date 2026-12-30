#!/usr/bin/env python3
"""Compile and prove the exact generated process backend (patch 0018).

Run from user/stdpal/ with:

    python3 process-harness/run.py

The syscall numbers and the limits of the arguments are re-read from the kernel
sources on every run and pinned against the backend's own constants, so a drift
fails closed. Each mutation of the generated backend must turn its named test
red; the backend is restored after them.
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
OUT = STDPAL / "target" / "process-harness"
SYS = STDPAL / "target/stdpal/rust-src/library/std/src/sys"
BACKEND = SYS / "process/reemplazo.rs"
TOOLCHAIN = "nightly-2026-11-20"
TESTS = 14

# Name, text of the backend, its replacement, and the test that must fail.
MUTATIONS = [
    ("arguments_are_not_counted",
     "if self.args.len() > MAX_ARGS {", "if false {",
     "a_fifth_argument_is_refused"),
    ("argument_bytes_are_not_counted",
     "if argv.len() > MAX_ARGV {", "if false {",
     "more_than_160_bytes_are_refused"),
    ("environment_is_ignored",
     "if !self.env.is_unchanged() || self.cwd.is_some() {", "if self.cwd.is_some() {",
     "environment_and_directory_are_unsupported"),
    ("streams_are_ignored",
     "if !matches!(stream.as_ref().unwrap_or(&default), Stdio::Inherit) {",
     "if let (_, _, true) = (stream, &default, false) {",
     "only_inherited_streams_are_supported"),
    ("kill_is_forgotten",
     "            self.killed = true;\n", "",
     "a_killed_child_did_not_succeed"),
    ("status_is_cut_to_a_byte",
     "match u8::try_from(answer) {", "match Ok::<u8, ()>(answer as u8) {",
     "a_status_out_of_range_is_an_error_and_stays_one"),
    ("ending_is_forgotten",
     "        if self.ending.is_none() {", "        if true {",
     "wait_asks_until_the_end_and_never_again"),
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


def pin_constants(backend: str) -> None:
    kernel = (KERNEL_REPO / "kernel/src/userland/spawn.rs").read_text(encoding="utf-8")
    for live, mine in (
        ("NR_SPAWN_PATH", "NR_SPAWN_PATH"), ("NR_WAITPID", "NR_WAITPID"),
        ("NR_KILL", "NR_KILL"), ("EBUSY", "EBUSY"),
        ("MAX_ARGC", "MAX_ARGS"), ("ARGV_STRINGS_CAP", "MAX_ARGV"),
    ):
        if constant(kernel, live) != constant(backend, mine):
            raise RuntimeError(f"{mine} differs from the kernel's {live}")
    # `sys/exit.rs` is not compiled here: a status outside 0 to 255 would be
    # taken for an errno by whoever waits.
    if "reemplazo_syscall(NR_EXIT, (code & 0xff) as u64, 0)" not in (
        SYS / "exit.rs"
    ).read_text(encoding="utf-8"):
        raise RuntimeError("sys/exit.rs does not limit the status to 0 to 255")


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
        "-o", str(binary), "process-harness/harness.rs",
    ])
    return str(binary)


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    run(["./prepare-sysroot.sh"])
    original = BACKEND.read_text(encoding="utf-8")
    pin_constants(original)
    tests = run([compile_harness("process-harness")])
    print(tests, end="")
    if f"test result: ok. {TESTS} passed;" not in tests:
        raise RuntimeError(f"the harness did not run exactly {TESTS} passing tests")
    try:
        for name, old, new, test in MUTATIONS:
            if original.count(old) != 1:
                raise RuntimeError(f"mutation {name}: {original.count(old)} anchors")
            BACKEND.write_text(original.replace(old, new), encoding="utf-8")
            mutant = compile_harness(f"mutant-{name}")
            red = run([mutant, "--exact", test], fails=True)
            if f"test {test} ... FAILED" not in red:
                raise RuntimeError(f"mutation {name} did not fail {test}")
            print(f"MUTATION name={name} intended_test={test} SURVIVORS=0")
    finally:
        BACKEND.write_text(original, encoding="utf-8")
    print(f"PROCESS_HARNESS_OK tests={TESTS} mutations={len(MUTATIONS)} survivors=0")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"PROCESS_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
