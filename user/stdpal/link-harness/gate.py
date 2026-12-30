#!/usr/bin/env python3
"""The ONE link gate for this workspace (issue #11).

A link is accepted only when all three hold:

1. the link selected exactly the overlay script of that example
   (``SCRIPTS``), whose later ``ENTRY`` roots it: ``std-linked.ld``
   (``ENTRY(main)``) for the ``#![no_main]`` examples, ``std-rt.ld``
   (``ENTRY(reemplazo_start)``) for ``std-rt``, which has a ``fn main``.
   ``user.ld`` alone (``ENTRY(_start)``, which the examples lack) is the
   husk recipe and is never an accepted selection;
2. the produced ELF has a non-zero ``e_entry``;
3. the image is at least ``MIN_IMAGE_BYTES`` (the real fixture is
   ~125 560 B; the husk is 1 080 B).

Everything else — a missing artifact, a non-ELF file, a zero entry, an
undersized image, the wrong script — is a REJECT (exit 1). ``run.py``
imports this module for its positive and negative legs; the xtask lane
shells the same CLI, so there is exactly one implementation:

    python3 link-harness/gate.py <elf> <link-arg-value> [<example>]
"""

from __future__ import annotations

import struct
import sys
from pathlib import Path

STDPAL = Path(__file__).resolve().parent.parent
# The only accepted linker script of each example (absolute, so the gate
# cannot be satisfied by a same-named copy elsewhere).
SCRIPTS = {
    example: (STDPAL / "examples" / script).resolve()
    for example, script in (
        ("std-linked", "std-linked.ld"),
        ("std-smoke", "std-linked.ld"),
        ("std-rt", "std-rt.ld"),
    )
}
# Size floor: the real linked image is ~125 560 B, the e_entry=0 husk is
# 1 080 B. 64 KiB sits an order of magnitude above the husk and well
# below the real image, so neither side of the gap can cross it.
MIN_IMAGE_BYTES = 64 * 1024


def gate(elf: Path, link_arg: str, example: str = "std-linked") -> tuple[bool, str]:
    """Return ``(accepted, report)`` for one link result."""
    # 1. The script selection: only the example's own.
    expected = SCRIPTS.get(example)
    if expected is None:
        return False, f"REJECT unknown example {example!r}"
    if not link_arg.startswith("-T"):
        return False, (
            f"REJECT link-arg {link_arg!r} does not select a linker script "
            f"(-T{expected} is the only accepted selection)"
        )
    script = Path(link_arg[len("-T"):])
    if not script.is_absolute():
        script = STDPAL / script
    script = script.resolve()
    if script != expected:
        return False, (
            f"REJECT linker script {script} is not the only accepted "
            f"selection {expected}"
        )

    # 2./3. The artifact itself.
    if not elf.is_file():
        return False, f"REJECT no artifact at {elf}"
    raw = elf.read_bytes()
    if len(raw) < 64 or raw[:4] != b"\x7fELF":
        return False, f"REJECT {elf} is not an ELF64 file ({len(raw)} B)"
    e_entry = struct.unpack_from("<Q", raw, 24)[0]
    if e_entry == 0:
        return False, (
            f"REJECT e_entry=0 husk: {len(raw)} B image linked without "
            f"{expected.name}"
        )
    if len(raw) < MIN_IMAGE_BYTES:
        return False, (
            f"REJECT image {len(raw)} B below the {MIN_IMAGE_BYTES} B floor "
            f"(e_entry={e_entry:#x})"
        )
    return True, (
        f"LINK_GATE_OK bytes={len(raw)} e_entry={e_entry:#x} "
        f"script={script}"
    )


def main(argv: list[str]) -> int:
    if len(argv) not in (3, 4):
        print(
            f"usage: {argv[0]} <elf> <link-arg-value> [<example>]   "
            f"(examples: {', '.join(SCRIPTS)}; default std-linked)",
            file=sys.stderr,
        )
        return 2
    accepted, report = gate(Path(argv[1]), argv[2], *argv[3:])
    stream = sys.stdout if accepted else sys.stderr
    print(report, file=stream)
    return 0 if accepted else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
