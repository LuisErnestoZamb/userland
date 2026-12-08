//! Mirror of the patched tree's `target_os = "reemplazo"` key-dispatch arm
//! (`sys/thread_local/mod.rs`): the same re-exports, so the backend's
//! `super::Key` resolves exactly as it does in the real std build.

#[path = "../../../target/stdpal/rust-src/library/std/src/sys/thread_local/key/reemplazo.rs"]
mod reemplazo;

pub(crate) use reemplazo::{Key, LazyKey, get, run_dtors, set};
