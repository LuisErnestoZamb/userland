//! Mirror of the patched tree's `target_os = "reemplazo"` key-dispatch arm
//! (`sys/thread_local/mod.rs`): the same re-exports, so the thread backend's
//! `crate::sys::thread_local::key::run_dtors` resolves exactly as it does in
//! the real std build.

#[allow(dead_code)]
#[path = "../../../target/stdpal/rust-src/library/std/src/sys/thread_local/key/reemplazo.rs"]
mod reemplazo;

// A mirror of the real dispatch arm's re-exports: `run_dtors` is consumed
// by the trampoline, and the mutation sweep that removes that call must
// still compile this mount.
#[allow(unused_imports)]
pub(crate) use reemplazo::{Key, LazyKey, run_dtors, set};
