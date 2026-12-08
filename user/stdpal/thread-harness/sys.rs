//! Mount of the shared seam, the thread and futex backends, and the TLS key
//! backend for the thread harness.
//!
//! Packet 41 §8.3's mount invariant: the seam lives at `sys::reemplazo`, so
//! the thread backend's `super::super::reemplazo` and the futex backend's
//! `super::super::super::reemplazo` both resolve to this one seam — the same
//! module shape the real patched tree has. File modules keep every `#[path]`
//! base a physically existing directory.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

pub mod sync;

pub mod thread;

pub mod thread_local;
