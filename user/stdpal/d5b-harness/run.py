#!/usr/bin/env python3
"""Compile and prove the generated random, args, fs, paths, env and errno backends.

Run from user/stdpal/ with:

    python3 d5b-harness/run.py

The syscall numbers, the open flags, the errnos and the size of a directory record
are re-read from the kernel sources on every run and pinned against the backend's
own constants, so a drift fails closed. So is the cursor of `readdir`: the backend
asks again until the kernel has no more entries, and no number of them is a limit.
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
OUT = STDPAL / "target" / "d5b-harness"
SYS = STDPAL / "target/stdpal/rust-src/library/std/src/sys"
TOOLCHAIN = "nightly-2026-11-20"
EXPECTED_TESTS = "test result: ok. 34 passed;"


def constant(source: str, name: str) -> int:
    match = re.search(
        rf"^\s*(?:pub\s+)?const\s+{name}\s*:\s*\w+\s*=\s*(-?0x[0-9a-fA-F]+|-?[0-9_]+)\s*;",
        source,
        flags=re.MULTILINE,
    )
    if match is None:
        raise RuntimeError(f"cannot re-read constant {name}")
    return int(match.group(1).replace("_", ""), 0)


def pin_listing(kernel: str, backend: str) -> None:
    """A listing goes on with the kernel's cursor until a call gives nothing."""
    if "fn sys_readdir(fd: u64, out: u64, len: u64, cursor: u64) -> i64" not in kernel:
        raise RuntimeError("the kernel's readdir has no cursor")
    if "DIRENT_SLOTS" in backend:
        raise RuntimeError("the backend has a fixed number of directory entries")
    if len(re.findall(r"\bNR_READDIR,", backend)) != 1:
        raise RuntimeError("the backend must ask for directory entries in one place")
    fill = re.search(r"\n    fn fill\(&mut self\).*?\n    }\n", backend, flags=re.DOTALL)
    step = re.search(
        r"\nimpl Iterator for ReadDir \{.*?\n}\n", backend, flags=re.DOTALL
    )
    if fill is None or step is None:
        raise RuntimeError("cannot find how the backend goes on with a listing")
    for body, text in (
        (fill.group(), "NR_READDIR,"),
        (fill.group(), "&raw mut self.cursor as u64"),
        (step.group(), "self.fill()"),
    ):
        if text not in body:
            raise RuntimeError(f"the listing does not go on: no {text}")


def pin_constants() -> None:
    kernel = (KERNEL_REPO / "kernel/src/userland/fs.rs").read_text(encoding="utf-8")
    volume = (KERNEL_REPO / "filestore/src/lib.rs").read_text(encoding="utf-8")
    backend = (SYS / "fs/reemplazo.rs").read_text(encoding="utf-8")
    pairs = [(name, name) for name in (
        "NR_OPEN", "NR_CLOSE", "NR_READ", "NR_WRITE", "NR_STAT", "NR_READDIR",
        "NR_SEEK", "NR_TRUNCATE", "O_RDONLY", "O_WRONLY", "O_RDWR", "O_CREAT",
        "O_EXCL",
        "O_TRUNC", "O_APPEND",
    )] + [("NR_FS_UNLINK", "NR_UNLINK"), ("NR_FS_RENAME", "NR_RENAME"),
         ("NR_FS_MKDIR", "NR_MKDIR"), ("NR_FS_RMDIR", "NR_RMDIR")]
    for live, mine in pairs:
        if constant(kernel, live) != constant(backend, mine):
            raise RuntimeError(f"{mine} differs from the kernel's {live}")
    vfs = (KERNEL_REPO / "kernel/src/userland/vfs.rs").read_text(encoding="utf-8")
    if constant(vfs, "DIRENT_LEN") != constant(backend, "DIRENT_LEN"):
        raise RuntimeError("DIRENT_LEN differs from the kernel's")
    pin_listing(kernel, backend)
    fake = (STDPAL / "d5b-harness/harness.rs").read_text(encoding="utf-8")
    for source, text in (
        (volume, "pub const DATA_CAP: usize = 32 * 1024;"),
        (fake, "const FILE_CAP: usize = 32 * 1024;"),
    ):
        if text not in source:
            raise RuntimeError(f"not found: {text}")
    syscall = (KERNEL_REPO / "kernel/src/userland/syscall.rs").read_text(encoding="utf-8")
    errors = (SYS / "io/error/reemplazo.rs").read_text(encoding="utf-8")
    for name in ("EINVAL", "EFAULT", "EIO", "E2BIG", "ENOEXEC", "EAGAIN",
                 "ENOMEM", "EPERM", "ENOENT", "EEXIST", "ENOTDIR", "ENOSPC",
                 "ENOTEMPTY", "ENOSYS"):
        if constant(syscall, name) != constant(errors, name):
            raise RuntimeError(f"{name} differs from the kernel's")


    spawn = (KERNEL_REPO / "kernel/src/userland/spawn.rs").read_text(encoding="utf-8")
    paths = (SYS / "paths/reemplazo.rs").read_text(encoding="utf-8")
    for live, mine, names in (
        (syscall, backend, ("EINVAL", "EPERM", "ENOENT", "EEXIST", "ENOTDIR")),
        (spawn, backend, ("EBUSY",)),
        (syscall, paths, ("ENOTDIR",)),
    ):
        for name in names:
            if constant(live, name) != constant(mine, name):
                raise RuntimeError(f"{name} of the backend differs from the kernel's")


def take_remove_dir_all() -> None:
    """Upstream's `remove_dir_all`, for the harness: the rest of its file needs more
    of `std` than there is here."""
    common = (SYS / "fs/common.rs").read_text(encoding="utf-8")
    start = common.index("pub fn remove_dir_all(")
    end = common.index("pub fn exists(")
    text = common[start:end]
    if text.count("\nfn ") != 1 or "fn remove_dir_all_recursive(" not in text:
        raise RuntimeError("sys/fs/common.rs has another remove_dir_all")
    (OUT / "remove_dir_all.rs").write_text(text, encoding="utf-8")


def run(command: list[str]) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        command, cwd=STDPAL, capture_output=True, text=True, timeout=600, check=False
    )
    if result.returncode != 0:
        print(result.stdout, result.stderr, file=sys.stderr)
        raise RuntimeError(f"{command[0]} exited {result.returncode}")
    return result


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    run(["./prepare-sysroot.sh"])
    pin_constants()
    take_remove_dir_all()
    binary = OUT / "d5b-harness"
    run([
        "rustc", f"+{TOOLCHAIN}", "--edition=2024", "--test", "-D", "warnings",
        "--cfg", "reemplazo_harness", "--check-cfg=cfg(reemplazo_harness)",
        "--check-cfg=cfg(test)",
        "-o", str(binary), "d5b-harness/harness.rs",
    ])
    tests = run([str(binary)])
    print(tests.stdout, end="")
    if EXPECTED_TESTS not in tests.stdout:
        raise RuntimeError("the harness did not run exactly 34 passing tests")
    print("D5B_HARNESS_OK tests=34")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"D5B_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
