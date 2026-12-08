//! Mount of the shared seam and the time/thread backends for the clock harness.
//!
//! Packet 35 §6.3: the seam lives at `sys::reemplazo`, the backends at
//! `sys::time::reemplazo` and `sys::thread::reemplazo`, so each backend's
//! `super::super::reemplazo` resolves to this one seam — the same module
//! shape the real patched tree has (`std::sys::reemplazo`). File modules
//! are used so every `#[path]` base is a physically existing directory.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

pub mod thread_local;

pub mod time;

pub mod thread;
