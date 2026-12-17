//! The first userland process: print a line through `Write`, then `Exit`.
//!
//! no_std, no_main, no heap. The C-level prologue lives in `start.S`; the
//! syscall glue in `sys.rs`. The ELF is placed by `user.ld`.
//!
//! The ring-3 surface is gated on `target_os = "none"` (the same idiom as
//! `user/desktop`): on a host build the crate compiles as a plain std binary
//! whose `main` is a stub, and host `cargo test` links libtest's std instead
//! of colliding with this crate's `#[panic_handler]`.
#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

mod sys;

// Assembled with the same AT&T option the kernel uses for its .S files.
#[cfg(target_os = "none")]
core::arch::global_asm!(include_str!("../start.S"), options(att_syntax));

/// Called by `_start` with the kernel-provided user stack aligned.
#[cfg(target_os = "none")]
#[unsafe(no_mangle)]
pub extern "C" fn main() -> ! {
    const MSG: &[u8] = b"hello from userland\n";
    let _ = sys::write(1, MSG);
    // Hito 2: exercise the real ring-3 `Yield` syscall before exiting. With
    // only this process runnable the scheduler returns the same frame, so
    // the call is a genuine cooperative handoff rather than a no-op stub.
    let _ = sys::yield_now();
    sys::exit(0)
}

/// Host stub: the canary's real body only runs under the kernel, and a host
/// build must not fail for lack of a `main` symbol (no libc `start` here).
#[cfg(not(target_os = "none"))]
fn main() {}

/// No unwinding in userland (panic=abort); a panic terminates the process.
/// Host builds must not define it: libtest's `std` owns the lang item there.
#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    sys::exit(1)
}
