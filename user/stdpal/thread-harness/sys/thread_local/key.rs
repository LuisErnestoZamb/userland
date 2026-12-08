//! Mirror of the patched tree's `target_os = "reemplazo"` key-dispatch arm
//! (`sys/thread_local/mod.rs`): the same re-exports, so the thread backend's
//! `crate::sys::thread_local::key::{KEY_TABLE_BYTES, run_dtors,
//! thread_create_begin}` and the harness's per-thread `set_current` probe
//! resolve exactly as they do in the real std build.

#[allow(dead_code)]
#[path = "../../../target/stdpal/rust-src/library/std/src/sys/thread_local/key/reemplazo.rs"]
mod reemplazo;

// A mirror of the real dispatch arm's re-exports: `run_dtors` and
// `thread_create_begin` are consumed by the thread backend, `KEY_TABLE_BYTES`
// by its compile-time fit assertion, and the mutation sweep that removes the
// walk call must still compile this mount.
#[allow(unused_imports)]
pub(crate) use reemplazo::{Key, KEY_TABLE_BYTES, LazyKey, get, run_dtors, set, thread_create_begin};
