//! Mirror of the patched tree's `target_os = "reemplazo"` key-dispatch arm:
//! `Key` because the backend itself names `super::Key`, `run_dtors`
//! because the thread backend's trampoline names it. `allow(dead_code)`
//! covers the key table the clock harness never drives (only `sleep` runs
//! here).

#[allow(dead_code)]
#[path = "../../../target/stdpal/rust-src/library/std/src/sys/thread_local/key/reemplazo.rs"]
mod reemplazo;

pub(crate) use reemplazo::{Key, run_dtors};
