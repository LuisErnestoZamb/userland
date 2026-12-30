//! UAL-4b shared-surface proof, run between the legacy editor and network tests.
//!
//! Pixels are written with ordinary CPL3 stores. The kernel then samples the
//! same bytes through physical frames, after which stale handles and stale VAs
//! must fail closed. There is no limit but the memory and the free addresses
//! (reemplazo issue #90): neither of live surfaces, nor of one's size, nor of how
//! many come and go.

use userlib as sys;

use super::{die, expect};

const WIDTH: usize = 64;
const HEIGHT: usize = 64;
const SURFACE_BYTES: usize = WIDTH * HEIGHT * 4;
const SMALL_BYTES: usize = 32 * 32 * 4;
/// Together more than 16 MiB, all that a process could once map in its life.
const SCREENS: usize = 8;
const PATTERN: &[u8; 16] = b"USER_SURFACE_OK\n";

pub fn prove() {
    // Negative ABI: malformed dimensions and forged handles never allocate or
    // map anything. map's fourth-number sibling read takes its len in r10.
    expect(
        sys::gfx_surface_create(0, 64) == sys::EINVAL,
        b"surface zero width accepted",
    );
    expect(
        sys::gfx_surface_create(16_384, 16_385) == sys::EINVAL
            && sys::gfx_surface_create(u64::MAX, 2) == sys::EINVAL,
        b"surface larger than the address space accepted",
    );
    expect(
        sys::gfx_surface_map(0) == sys::EINVAL,
        b"surface handle zero mapped",
    );
    expect(
        sys::gfx_surface_map(-1) == sys::EINVAL,
        b"surface handle -1 mapped",
    );

    let handle = sys::gfx_surface_create(WIDTH as u64, HEIGHT as u64);
    expect(handle > 0, b"surface create");
    let va = sys::gfx_surface_map(handle);
    expect(va > 0 && (va as u64).is_multiple_of(4096), b"surface map");

    {
        // SAFETY: successful gfx_surface_map returned this process's writable
        // 64x64x4 mapping, whose exact mapped length is SURFACE_BYTES. This is
        // the only ring-3 slice and it is not used after gfx_surface_unmap.
        let pixels = unsafe { core::slice::from_raw_parts_mut(va as *mut u8, SURFACE_BYTES) };
        expect(pixels[..4] == [0, 0, 0, 0], b"surface not zero-filled");
        pixels[..PATTERN.len()].copy_from_slice(PATTERN);
        for (index, byte) in pixels[PATTERN.len()..64].iter_mut().enumerate() {
            *byte = if index % 2 == 0 { 0x55 } else { 0xAA };
        }
    }

    // This buffer is deliberately stack-local: an all-zero static would add
    // .bss and can make rust-lld emit the second R|W PT_LOAD the U1 loader
    // refuses. The kernel copies from physical frames, not from `va`.
    let mut back = [0u8; 16];
    expect(
        sys::gfx_surface_read(handle, 0, &mut back) == back.len() as i64,
        b"surface physical read length",
    );
    expect(back == *PATTERN, b"surface physical read bytes");

    expect(sys::gfx_surface_unmap(handle) == 0, b"surface unmap");
    expect(
        sys::gfx_surface_map(handle) == sys::EINVAL,
        b"stale surface handle remapped",
    );
    expect(
        sys::gfx_surface_read(handle, 0, &mut back) == sys::EINVAL,
        b"stale surface handle read",
    );
    // No invalid Rust slice is manufactured: write_raw passes the stale VA as
    // an integer and the kernel must reject it before any dereference.
    expect(
        sys::write_raw(1, va as *const u8, 4) == sys::EFAULT,
        b"stale surface VA accepted by write",
    );
    expect(
        sys::gfx_surface_unmap(handle) == sys::EINVAL,
        b"duplicate surface unmap",
    );

    // D-27: a created-but-never-mapped surface has the same explicit release
    // path. Retirement invalidates the generation, so both a duplicate release
    // and a later map of the old handle fail closed.
    let never_mapped = sys::gfx_surface_create(WIDTH as u64, HEIGHT as u64);
    expect(never_mapped > 0, b"never-mapped surface create");
    expect(
        sys::gfx_surface_unmap(never_mapped) == 0,
        b"never-mapped surface release",
    );
    expect(
        sys::gfx_surface_unmap(never_mapped) == sys::EINVAL,
        b"duplicate never-mapped surface release",
    );
    expect(
        sys::gfx_surface_map(never_mapped) == sys::EINVAL,
        b"released never-mapped surface mapped",
    );

    // The addresses of the unmapped surface are free for an anonymous mapping.
    let anonymous = match sys::mmap(4096) {
        Ok(pointer) => pointer,
        Err(_) => die(b"anonymous mmap after surface"),
    };
    expect(
        anonymous.as_ptr() as i64 == va,
        b"surface addresses not used again",
    );
    expect(
        sys::munmap(anonymous, 4096) == 0,
        b"anonymous munmap after surface",
    );
    screens();

    // Three at one time, each at a place of its own.
    let second = sys::gfx_surface_create(32, 32);
    let third = sys::gfx_surface_create(32, 32);
    let fourth = sys::gfx_surface_create(8, 8);
    expect(
        second > 0 && third > 0 && fourth > 0,
        b"three live surfaces",
    );
    let second_va = sys::gfx_surface_map(second);
    let third_va = sys::gfx_surface_map(third);
    let fourth_va = sys::gfx_surface_map(fourth);
    expect(
        second_va > 0 && third_va > second_va && fourth_va > third_va,
        b"live surfaces share an address",
    );
    {
        // SAFETY: second_va is a live 32x32x4 mapping owned by this process;
        // the slice is scoped to these two plain stores and never reused.
        let pixels = unsafe { core::slice::from_raw_parts_mut(second_va as *mut u8, SMALL_BYTES) };
        pixels[0] = 0xA5;
        pixels[SMALL_BYTES - 1] = 0x5A;
    }
    let mut first = [0u8; 1];
    let mut last = [0u8; 1];
    expect(
        sys::gfx_surface_read(second, 0, &mut first) == 1 && first[0] == 0xA5,
        b"second surface changed beside others",
    );
    expect(
        sys::gfx_surface_read(second, (SMALL_BYTES - 1) as u64, &mut last) == 1 && last[0] == 0x5A,
        b"second surface tail changed beside others",
    );
    expect(
        sys::gfx_surface_unmap(second) == 0
            && sys::gfx_surface_unmap(third) == 0
            && sys::gfx_surface_unmap(fourth) == 0,
        b"live surfaces missing",
    );

    sys::write_str("USER_SURFACE_OK\n");
}

/// Surfaces larger than a full screen that come and go, one after the other.
fn screens() {
    let mut place = 0;
    for _ in 0..SCREENS {
        let handle = sys::gfx_surface_create(1281, 800);
        expect(handle > 0, b"surface larger than a screen");
        let va = sys::gfx_surface_map(handle);
        expect(va > 0, b"surface larger than a screen not mapped");
        expect(
            place == 0 || va == place,
            b"surface that came and went took new addresses",
        );
        place = va;
        // SAFETY: gfx_surface_map returned a live, writable mapping of
        // 1281x800x4 bytes, and this is its last pixel. It is aligned and nothing
        // else refers to it.
        let old = unsafe { (va as *mut u32).add(1281 * 800 - 1).replace(0x5A5A_5A5A) };
        expect(old == 0, b"surface with the pixels of another");
        let mut last = [0u8; 4];
        expect(
            sys::gfx_surface_read(handle, (1281 * 800 - 1) * 4, &mut last) == 4
                && last == [0x5A; 4],
            b"last pixel of a large surface",
        );
        expect(sys::gfx_surface_unmap(handle) == 0, b"large surface unmap");
    }
}
