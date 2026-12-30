//! Mount of the shared seam, the stdio backend and the TLS key backend for
//! the stdio harness.
//!
//! Packet 35 §6.3's mount invariant: the seam lives at `sys::reemplazo`, so
//! the stdio backend's `super::super::reemplazo` resolves to this one seam —
//! the same module shape the real patched tree has. File modules keep every
//! `#[path]` base a physically existing directory.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

pub mod pipe;

pub mod stdio;

pub mod thread_local;

/// Mirror of std's `DEFAULT_BUF_SIZE` (`alloc/src/io/read.rs`): the value is
/// pinned against the vendored source by run.py on every run.
pub mod io {
    pub const DEFAULT_BUF_SIZE: usize = 8192;
}
