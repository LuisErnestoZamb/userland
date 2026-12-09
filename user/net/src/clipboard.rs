//! ABI 74–76 clipboard proof, run between the GPUI and network proofs.
//!
//! The kernel owns one 4 KiB selection slot (`kernel/src/clipboard.rs`); these
//! three syscalls are its only ring-3 face and access is **global** — any
//! process may read or replace it (operator decision, issue #14). This proof
//! therefore needs no handle, no owner handshake and no `EPERM` case; it
//! exercises the whole contract:
//!
//! 1. `clip_clear` then a `clip_get` on the empty selection returns `0`;
//! 2. `clip_set(payload)` followed by `clip_get` is **byte-exact**;
//! 3. a destination smaller than the selection fails closed with `EINVAL` and
//!    leaves every byte of the buffer untouched (including a zero-length
//!    destination), while a destination of **exactly** the selection's length
//!    is accepted — the two edges are distinct cases;
//! 4. an oversized `clip_set` is `EINVAL` **and leaves the selection intact**;
//! 5. a second `clip_set` replaces the whole selection (no tail from the
//!    previous one) — the substrate's "set replaces" rule;
//! 6. `clip_clear` empties it and a final `clip_get` returns `0`.
//!
//! On success it prints `CLIPBOARD_OK`; any mismatch calls `die` so the boot
//! fails loudly instead of letting the marker mask it.

use userlib as sys;

use super::{expect, write_u64};

const PAYLOAD: &[u8] = b"reemplazo clipboard proof\n";
const SECOND: &[u8] = b"second selection";
/// The substrate's `CLIPBOARD_CAP`, mirrored here to build the oversized set.
const CAP: usize = 4096;
/// Sentinel for the untouched-byte checks: any write shows up here.
const SENTINEL: u8 = 0x5A;

pub fn prove() {
    // Stack-local buffers on purpose: an all-zero static would add .bss and
    // can make rust-lld emit the second R|W PT_LOAD the U1 loader refuses.
    let mut out = [0u8; 64];
    let mut small = [SENTINEL; 8];
    let mut empty = [SENTINEL; 0];
    let oversize = [0u8; CAP + 1];

    // (1) A known-empty start, and an empty selection copies nothing.
    expect(sys::clip_clear() == 0, b"clip_clear (initial)");
    expect(sys::clip_get(&mut out) == 0, b"empty selection read");

    // (2) Round-trip: exact length and exact bytes.
    expect(sys::clip_set(PAYLOAD) == 0, b"clip_set payload");
    let n = sys::clip_get(&mut out);
    expect(n == PAYLOAD.len() as i64, b"clip_get length");
    expect(&out[..PAYLOAD.len()] == PAYLOAD, b"clip_get bytes");

    // (2b) The **exact-size** boundary: a destination of exactly the
    // selection's length is accepted (`cap == staged` is the inclusive edge,
    // not a refusal) and copies every byte.
    let mut exact = [SENTINEL; PAYLOAD.len()];
    let n = sys::clip_get(&mut exact);
    expect(n == PAYLOAD.len() as i64, b"exact-size clip_get length");
    expect(&exact[..] == PAYLOAD, b"exact-size clip_get bytes");

    // (2c) **One byte short** is refused and leaves the buffer untouched. This
    // is the `cap == staged - 1` edge: the kernel must compare the selection
    // against the destination exactly, or the copy writes past the validated
    // window (clippy-free review finding on the first slice).
    let mut one_short = [SENTINEL; PAYLOAD.len() - 1];
    expect(
        sys::clip_get(&mut one_short) == sys::EINVAL,
        b"one-short clip_get accepted",
    );
    expect(
        one_short == [SENTINEL; PAYLOAD.len() - 1],
        b"one-short clip_get wrote bytes",
    );

    // (3) A too-small destination is refused before any byte is written.
    expect(
        sys::clip_get(&mut small) == sys::EINVAL,
        b"short clip_get accepted",
    );
    expect(small == [SENTINEL; 8], b"short clip_get wrote bytes");
    expect(
        sys::clip_get(&mut empty) == sys::EINVAL,
        b"zero-length clip_get accepted",
    );

    // (4) An oversized payload is refused and must not disturb the selection.
    expect(
        sys::clip_set(&oversize) == sys::EINVAL,
        b"oversized clip_set accepted",
    );
    let n = sys::clip_get(&mut out);
    expect(n == PAYLOAD.len() as i64, b"oversized set changed length");
    expect(
        &out[..PAYLOAD.len()] == PAYLOAD,
        b"oversized set changed bytes",
    );

    // (5) `set` replaces the whole selection: a shorter payload leaves no tail
    // from the previous one (the kernel scrubs it, the length is exact).
    expect(sys::clip_set(SECOND) == 0, b"clip_set second");
    let n = sys::clip_get(&mut out);
    expect(n == SECOND.len() as i64, b"replacement length");
    expect(&out[..SECOND.len()] == SECOND, b"replacement bytes");

    // (6) Clear empties it; the next read is a genuine zero, not stale bytes.
    expect(sys::clip_clear() == 0, b"clip_clear (final)");
    expect(sys::clip_get(&mut out) == 0, b"clear left a selection");

    sys::write_str("CLIPBOARD_OK bytes=");
    write_u64(PAYLOAD.len() as u64);
    sys::write_str("\n");
}
