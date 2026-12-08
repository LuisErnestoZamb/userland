//! Mount of the thread (sleep) backend inside the harness's `sys` module.
//!
//! `allow(dead_code)`: this harness exercises `sleep` only; the backend's
//! `Thread`/trampoline half (packet 41 §8.4) exists so the exact generated
//! file compiles unchanged across the series.

#[allow(dead_code)]
#[path = "../../target/stdpal/rust-src/library/std/src/sys/thread/reemplazo.rs"]
pub mod reemplazo;
