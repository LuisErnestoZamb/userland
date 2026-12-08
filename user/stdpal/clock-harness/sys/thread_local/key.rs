//! Mirror of the patched tree's `target_os = "reemplazo"` key-dispatch arm:
//! `Key` because the backend itself names `super::Key`, `run_dtors` because
//! the thread backend's trampoline names it, and `KEY_TABLE_BYTES` +
//! `thread_create_begin` because `Thread::new` uses both (the clock harness
//! never spawns, but the thread backend still compiles). `allow(dead_code)`
//! covers the key table the clock harness never drives (only `sleep` runs
//! here).

#[allow(dead_code)]
#[path = "../../../target/stdpal/rust-src/library/std/src/sys/thread_local/key/reemplazo.rs"]
mod reemplazo;

#[allow(unused_imports)]
pub(crate) use reemplazo::{Key, KEY_TABLE_BYTES, run_dtors, thread_create_begin};
