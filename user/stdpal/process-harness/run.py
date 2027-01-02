#!/usr/bin/env python3
"""Compile and prove the exact generated process backend (patches 0018,
0021, 0023 to 0026, 0029 and 0035).

Run from user/stdpal/ with:

    python3 process-harness/run.py

The syscall numbers and the fake kernel's limit of the arguments are re-read from the kernel
sources on every run and pinned against the copies here, so a drift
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
TESTS = 27

# Name, text of the backend, its replacement, and the test that must fail.
MUTATIONS = [
    ("later_arguments_are_dropped",
     "        for arg in &self.args {", "        for arg in self.args.iter().take(4) {",
     "many_and_large_arguments_arrive_whole"),
    ("arguments_are_cut_to_what_fits",
     "        Ok(argv)\n", "        argv.truncate(16 * 1024);\n        Ok(argv)\n",
     "arguments_that_do_not_fit_in_the_child_are_an_error"),
    ("environment_is_ignored",
     "if !self.env.capture().is_empty() || ", "if ",
     "environment_and_directory_are_unsupported"),
    ("the_directory_is_ignored",
     " || self.directory()? != Path::new(\"/\") {", " {\n            let _ = self.directory()?;",
     "environment_and_directory_are_unsupported"),
    ("other_streams_are_inherited",
     "            _ => return unsupported(),", "            _ => REQUEST_INHERIT,",
     "other_streams_are_unsupported"),
    ("a_file_is_the_parents_stream",
     "Stdio::InheritFile(file) => file.fd(),", "Stdio::InheritFile(_) => REQUEST_INHERIT,",
     "a_file_is_shared_with_the_children_and_keeps_its_position"),
    ("a_file_loses_its_tag",
     "Stdio::InheritFile(file) => file.fd(),",
     "Stdio::InheritFile(file) => file.fd() & 0xfff_ffff,",
     "a_file_that_is_not_open_for_the_stream_is_refused"),
    ("the_childs_ends_stay_open",
     "        drop([stdin.theirs, stdout.theirs, stderr.theirs]);",
     "        std::mem::forget([stdin.theirs, stdout.theirs, stderr.theirs]);",
     "each_stream_has_its_place_in_the_map"),
    ("the_input_of_output_is_a_pipe",
     "let default_stdin = if needs_stdin {", "let default_stdin = if needs_stdin || true {",
     "output_takes_both_streams_in_any_order"),
    ("the_input_of_output_stays_open",
     "    drop(pipes.stdin);", "    std::mem::forget(pipes.stdin);",
     "output_gives_the_status_and_only_what_is_piped"),
    ("one_stream_after_the_other",
     "    if let Err(error) = read_both((pipes.stdout, &mut stdout), (pipes.stderr, &mut stderr)) {",
     "    if let Err(error) = read_both((pipes.stdout, &mut stdout), (None, &mut Vec::new()))"
     ".and(read_both((None, &mut Vec::new()), (pipes.stderr, &mut stderr))) {",
     "output_takes_both_streams_in_any_order"),
    ("a_silent_child_is_not_killed",
     "        let _ = process.kill();\n", "",
     "a_slow_child_has_time_and_a_silent_one_is_an_error"),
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
        ("NR_SPAWN_STDIO", "NR_SPAWN_STDIO"), ("NR_WAITPID", "NR_WAITPID"),
        ("NR_KILL", "NR_KILL"), ("EBUSY", "EBUSY"),
    ):
        if constant(kernel, live) != constant(backend, mine):
            raise RuntimeError(f"{mine} differs from the kernel's {live}")
    # The fake kernel takes as many bytes of arguments as the real one gives a
    # child with the smallest stack (issue #95): a quarter of its 64 KiB.
    policy = (KERNEL_REPO / "mmpolicy/src/stack.rs").read_text(encoding="utf-8")
    fake = (STDPAL / "process-harness/harness.rs").read_text(encoding="utf-8")
    for source, text in (
        (policy, "pub const MIN: u64 = 64 * 1024;"),
        (policy, "pub const ARGV_PART: u64 = 4;"),
        (policy, "    len <= size / ARGV_PART\n"),
        (kernel, "if !stack::argv_fits(stack_size, count_args(argv), len) {\n        return Err(E2BIG);"),
        (kernel, "let argv = user_argv(argv_ptr, argv_len, stack_size)?;"),
        (fake, "const ARGV_STRINGS_CAP: usize = 16 * 1024;"),
    ):
        if source.count(text) != 1:
            raise RuntimeError(f"not found once: {text}")
    table = (KERNEL_REPO / "fdtable/src/pipes.rs").read_text(encoding="utf-8")
    fake = (STDPAL / "process-harness/harness.rs").read_text(encoding="utf-8")
    for name in ("MIN_CAPACITY", "MAX_CAPACITY"):
        if constant(table, name) != constant(fake, name):
            raise RuntimeError(f"the harness's {name} differs from the kernel's")
    requests = (KERNEL_REPO / "fdtable/src/stdio.rs").read_text(encoding="utf-8")
    for name in ("REQUEST_INHERIT", "REQUEST_NULL"):
        if constant(requests, name) != constant(backend, name):
            raise RuntimeError(f"{name} differs from the kernel's")
    for line in ("pub const FILE_FD_TAG: u64 = 0x4000_0000;", "pub const FILE_FD_BITS: u32 = 28;"):
        if line not in requests:
            raise RuntimeError(f"the kernel's `{line}` changed")
    # The harness has a file of its own, with the same accessor.
    files = (SYS / "fs/reemplazo.rs").read_text(encoding="utf-8")
    if "pub(crate) fn fd(&self) -> u64 {\n        self.descriptor.fd\n    }" not in files:
        raise RuntimeError("File::fd does not give the descriptor")
    # Upstream's `wait_with_output` panics when a read fails, and a child that is
    # silent for a minute is such a failure here. It is not compiled here either.
    shared = (SYS.parent / "process.rs").read_text(encoding="utf-8")
    body = shared[shared.index("pub fn wait_with_output("):].split("self.wait()?", 1)[0]
    if "unwrap()" in body or body.count("res?;") != 3:
        raise RuntimeError("wait_with_output panics when a read fails")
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
