#!/usr/bin/env python3
"""Compile, gate and ISA-scan the patched-`std` links (issues #11 + #17).

Run from user/stdpal/:

    python3 link-harness/run.py                       # the full suite
    python3 link-harness/run.py --emit <path> [--example std-smoke]

The full suite:

1. prepare the patched `rust-src` tree (`prepare-sysroot.sh`);
2. **the ONE link step of this workspace** —
   `cargo rustc … --example std-linked -- -C link-arg=-T$PWD/examples/std-linked.ld`
   — whose result must pass `gate.gate()` (non-zero `e_entry`, at least
   64 KiB, and that overlay script is the *only* accepted selection) and
   `scan_isa.py` (`ISA_SCAN_OK`, no post-x86-64-v1 instruction);
3. **the negative leg**: the same link *without* `-C link-arg=-T…`, which
   is the historical 1 080-byte `e_entry=0` husk — and the very same gate
   must REJECT it. The rejection is asserted (red on purpose): a gate that
   accepts the husk fails this suite;
4. **the runtime leg** (reemplazo issue #78, S3): `std-rt`, which has an
   ordinary `fn main`, links with `std-rt.ld`; its entry address must be that
   of `reemplazo_start`, and `lang_start` must be in the image. With the script
   of the other examples, whose entry skips the runtime, the gate must
   REJECT it.

`--emit` runs steps 1–2 for one example (the xtask lane's ring-3
consumer, e.g. `std-smoke`) and copies the gated ELF to `<path>` — the
lane never links anything itself, so the gate stays in one place.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import shlex
import struct
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate  # noqa: E402  (same-directory import by design)

STDPAL = Path(__file__).resolve().parent.parent
OUT = STDPAL / "target" / "link-harness"
LOGS = OUT / "logs"
TOOLCHAIN = "nightly-2026-11-20"
TARGET_JSON = "targets/x86_64-reemplazo-user.json"
TARGET_DIR = "x86_64-reemplazo-user"
# The negative leg gets its own cargo target directory: its artifact must
# never be able to overwrite (or be mistaken for) the gated positive one,
# regardless of how cargo fingerprints `cargo rustc --` extra args.
HUSK_TARGET_DIR = OUT / "husk-target"
ISA_SCAN = STDPAL / "scan_isa.py"
TARGET_CFG_SH = STDPAL / "target-cfg.sh"


def run(
    command: list[str],
    log: Path,
    expected: int | None = 0,
    timeout: int = 1800,
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    """Run a command with separated streams and a wall-clock bound."""
    printable = shlex.join(command)
    try:
        result = subprocess.run(
            command,
            cwd=STDPAL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env or dict(os.environ),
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


def prepare() -> str:
    """Regenerate the patched rust-src tree; return its library/ path."""
    prepared = run(["./prepare-sysroot.sh"], LOGS / "prepare.log", timeout=1000)
    library = (STDPAL / "target/stdpal/rust-src/library").resolve()
    if Path(prepared.stdout.strip()).resolve() != library:
        raise RuntimeError(
            f"preparer returned unexpected path: {prepared.stdout.strip()!r}"
        )
    return str(library)


def build_command(example: str, overlay: Path | None) -> list[str]:
    """The one link step: the documented invocation (PATCHING.md).

    `overlay` is the `-C link-arg=-T…` selection (`gate.SCRIPTS`); `None`
    reproduces the husk recipe on purpose (the negative leg).
    """
    command = [
        "cargo",
        f"+{TOOLCHAIN}",
        "-Zjson-target-spec",
        "rustc",
        "--release",
        "-Z",
        "build-std=std,panic_abort",
        "-Z",
        "build-std-features=compiler-builtins-mem",
        "--target",
        TARGET_JSON,
        "--example",
        example,
    ]
    if overlay is not None:
        # Two argv elements, exactly as the shell splits the documented
        # invocation: `-C` and `link-arg=-T…`. One string with a space
        # becomes `-C " link-arg=…"` and rustc rejects it.
        command += ["--", "-C", f"link-arg=-T{overlay}"]
    return command


def artifact_path(example: str, target_dir: Path | None = None) -> Path:
    root = target_dir if target_dir is not None else STDPAL / "target"
    return root / TARGET_DIR / "release" / "examples" / example


def build_env(rust_src: str, target_dir: Path | None) -> dict[str, str]:
    env = dict(os.environ)
    env["__CARGO_TESTS_ONLY_SRC_ROOT"] = rust_src
    if target_dir is not None:
        env["CARGO_TARGET_DIR"] = str(target_dir)
    return env


def assert_zero_diagnostics(stderr: str, context: str) -> None:
    """The recorded `std build 0 diag` invariant, enforced here.

    A `cannot find entry symbol` warning is the husk's signature and is
    never acceptable on the gated leg; any other rustc diagnostic fails
    the same way instead of scrolling past unnoticed.

    One cargo-level summary is excluded: the future-incompat notice for
    upstream `core`'s vendored stdarch/portable-simd
    (`#[target_feature(enable = "avx2")]` on an SSE-less x86_64 target,
    rust-lang/rust#117938). It is not this workspace's code, it cannot
    be fixed here, and the ISA scan over the linked image is the
    executable backstop: any SIMD that ever reached the image would fail
    `scan_isa.py` before this gate accepts it.
    """
    diagnostics = [
        line
        for line in stderr.splitlines()
        if re.match(r"^(error|warning)(\[|:)", line.strip())
        and "rejected by a future version of Rust" not in line
    ]
    if diagnostics:
        raise RuntimeError(
            f"{context}: {len(diagnostics)} build diagnostic(s), expected 0: "
            + " | ".join(diagnostics[:5])
        )


def toolchain_objdump() -> Path | None:
    """The pinned nightly's llvm-objdump (llvm-tools), the reliable
    disassembler on this host; `None` when the component is missing."""
    try:
        sysroot = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--print", "sysroot"],
            cwd=STDPAL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            check=False,
            timeout=120,
        ).stdout.strip()
        probe = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "-vV"],
            cwd=STDPAL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            check=False,
            timeout=120,
        ).stdout
        host = next(
            (line.removeprefix("host: ").strip() for line in probe.splitlines()
             if line.startswith("host: ")),
            "",
        )
        candidate = Path(sysroot) / "lib" / "rustlib" / host / "bin" / "llvm-objdump"
        return candidate if candidate.is_file() else None
    except OSError:
        return None


def isa_scan(elf: Path, label: str) -> str:
    """Disassemble the gated image and require ISA_SCAN_OK."""
    disasm = LOGS / f"{label}.disasm"
    cfg = LOGS / "target-cfg.txt"
    candidates: list[list[str]] = []
    toolchain_dump = toolchain_objdump()
    if toolchain_dump is not None:
        candidates.append([str(toolchain_dump), "-d"])
    candidates += [["llvm-objdump", "-d"], ["objdump", "-d"]]
    objdump = None
    for command in candidates:
        try:
            result = subprocess.run(
                [*command, str(elf)],
                cwd=STDPAL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                check=False,
            )
        except OSError:
            continue
        objdump = result
        if result.returncode == 0 and result.stdout.strip():
            break
    if objdump is None or objdump.returncode != 0 or not objdump.stdout.strip():
        raise RuntimeError(
            f"no disassembler produced output for {elf}: "
            f"{(objdump.stderr if objdump else 'no objdump')[:200]}"
        )
    disasm.write_text(objdump.stdout, encoding="utf-8")
    run(["./target-cfg.sh", str(cfg)], LOGS / f"{label}-cfg.log", timeout=300)
    scanned = run(
        [sys.executable, str(ISA_SCAN), str(disasm), str(cfg)],
        LOGS / f"{label}-isa.log",
    )
    if "ISA_SCAN_OK" not in scanned.stdout:
        raise RuntimeError(f"ISA scan did not report ISA_SCAN_OK; see {LOGS}")
    return scanned.stdout.strip()


def gated_link(example: str, rust_src: str, label: str) -> tuple[Path, str]:
    """Link `example` through the ONE link step and gate the result."""
    overlay = gate.SCRIPTS.get(example)
    if overlay is None:
        raise RuntimeError(f"no linker script for the example {example!r}")
    command = build_command(example, overlay)
    result = run(command, LOGS / f"{label}-link.log", env=build_env(rust_src, None))
    assert_zero_diagnostics(result.stderr, f"{label} link")
    elf = artifact_path(example)
    accepted, report = gate.gate(elf, f"-T{overlay}", example)
    if not accepted:
        raise RuntimeError(f"{label}: the gate refused the real link: {report}")
    print(report, flush=True)
    return elf, report


def runtime_leg(rust_src: str) -> None:
    """`std-rt` starts at `std`'s own entry and goes through `lang_start`."""
    elf, _ = gated_link("std-rt", rust_src, "runtime")
    print(isa_scan(elf, "std-rt"), flush=True)
    symbols = dict(
        (name, int(address, 16))
        for address, name in re.findall(
            r"^([0-9a-f]{16}) <(.+)>:$",
            (LOGS / "std-rt.disasm").read_text(encoding="utf-8"),
            flags=re.MULTILINE,
        )
    )
    entry = struct.unpack_from("<Q", elf.read_bytes(), 24)[0]
    if symbols.get("reemplazo_start") != entry:
        raise RuntimeError(f"std-rt: the entry {entry:#x} is not reemplazo_start")
    if not any("lang_start" in name for name in symbols):
        raise RuntimeError("std-rt: lang_start is not in the image")
    accepted, report = gate.gate(elf, f"-T{gate.SCRIPTS['std-linked']}", "std-rt")
    if accepted:
        raise RuntimeError(f"the gate ACCEPTED std-rt with ENTRY(main): {report}")
    print(f"LINK_HARNESS_RUNTIME_OK entry={entry:#x} | {report}", flush=True)


def full_suite() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    rust_src = prepare()
    print(f"LINK_HARNESS_PREPARE_OK {rust_src}", flush=True)

    # Positive leg: the documented invocation, gated and ISA-scanned.
    elf, _ = gated_link("std-linked", rust_src, "positive")
    scan_report = isa_scan(elf, "std-linked")
    print(scan_report, flush=True)

    # Negative leg: the same link WITHOUT the overlay script. The husk it
    # produces is exactly what issue #11 found; the gate must reject it —
    # twice: once because no accepted script was selected at all, and once
    # against the artifact's own shape (e_entry=0 / size floor), so neither
    # check can be vacuous.
    command = build_command("std-linked", None)
    result = run(
        command,
        LOGS / "negative-link.log",
        expected=None,
        env=build_env(rust_src, HUSK_TARGET_DIR),
    )
    husk = artifact_path("std-linked", HUSK_TARGET_DIR)
    overlay = gate.SCRIPTS["std-linked"]
    accepted_no_script, report_no_script = gate.gate(husk, "")
    if accepted_no_script:
        raise RuntimeError(
            f"the gate ACCEPTED a link with no -T selection ({report_no_script}) "
            "— issue #11 regression"
        )
    accepted_shape, report_shape = gate.gate(husk, f"-T{overlay}")
    if accepted_shape:
        raise RuntimeError(
            f"the gate ACCEPTED the no-overlay husk ({report_shape}) "
            "— issue #11 regression"
        )
    if not husk.is_file():
        # Loud, but not a failure: cargo refusing to link at all is also a
        # rejection — it is just weaker evidence than the documented husk.
        print(
            f"LINK_HARNESS_HUSK_REJECTED cargo_exit={result.returncode} "
            "(no artifact produced)",
            flush=True,
        )
    else:
        raw = husk.read_bytes()
        print(
            f"LINK_HARNESS_HUSK_REJECTED cargo_exit={result.returncode} "
            f"bytes={len(raw)} | {report_no_script} | {report_shape}",
            flush=True,
        )
    runtime_leg(rust_src)
    print(
        "LINK_HARNESS_OK prepare=1 link=accept husk=reject runtime=ok "
        f"isa=ok instructions={scan_report.split('instructions=')[1].split()[0]}",
        flush=True,
    )
    return 0


def emit(dest: Path, example: str) -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    rust_src = prepare()
    elf, report = gated_link(example, rust_src, f"emit-{example}")
    scan_report = isa_scan(elf, example)
    print(scan_report, flush=True)
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(elf.read_bytes())
    print(f"LINK_EMIT_OK {dest} bytes={dest.stat().st_size}", flush=True)
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        prog="link-harness/run.py",
        description="the one std-linked link gate (issue #11) + the emit path "
        "for the ring-3 consumer lane (issue #17)",
    )
    parser.add_argument(
        "--emit",
        metavar="PATH",
        help="build+gate one example and copy the ELF to PATH (xtask lane)",
    )
    parser.add_argument(
        "--example",
        default="std-smoke",
        help="example name for --emit (default: std-smoke)",
    )
    args = parser.parse_args(argv[1:])
    if args.emit:
        return emit(Path(args.emit), args.example)
    return full_suite()


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv))
    except Exception as error:  # noqa: BLE001 — one loud fail-closed line
        print(f"LINK_HARNESS_FAIL: {error}", file=sys.stderr)
        raise SystemExit(1)
