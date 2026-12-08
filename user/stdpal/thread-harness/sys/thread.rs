//! Mount of the thread backend inside the harness's `sys` module.
//!
//! `allow(dead_code)`: the harness drives `Thread`/join/trampoline/`
//! yield_now`/`available_parallelism`, not `sleep` (the clock harness
//! owns that proof), so the sleep half is compiled but unreferenced.

#[allow(dead_code)]
#[path = "../../target/stdpal/rust-src/library/std/src/sys/thread/reemplazo.rs"]
pub mod reemplazo;
