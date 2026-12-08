//! Mirror of the patched tree's `target_os = "reemplazo"` key-dispatch arm
//! (`sys/thread_local/mod.rs`): the same re-exports, so the backend's
//! `super::Key` and the thread backend's `KEY_TABLE_BYTES` /
//! `thread_create_begin` / `run_dtors` resolve exactly as they do in the real
//! std build.

#[path = "../../../target/stdpal/rust-src/library/std/src/sys/thread_local/key/reemplazo.rs"]
mod reemplazo;

#[allow(unused_imports)]
pub(crate) use reemplazo::{Key, KEY_TABLE_BYTES, LazyKey, get, run_dtors, set, thread_create_begin};
