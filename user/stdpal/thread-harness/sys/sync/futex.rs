//! Mount of the futex backend inside the harness's `sys::sync` module.
//!
//! `allow(dead_code)`: the `Futex`/`SmallFutex` aliases belong to the
//! four sync primitives (compiled by the `std` build), not to this
//! harness's direct `futex_wait`/`futex_wake` proofs.

#[allow(dead_code)]
#[path = "../../../target/stdpal/rust-src/library/std/src/sys/sync/futex/reemplazo.rs"]
pub mod reemplazo;
