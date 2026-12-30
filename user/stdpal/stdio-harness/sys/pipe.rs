//! Mount of the wait for a pipe, which the stdio backend uses. The console of
//! this harness never answers `EAGAIN`; `pipe-harness` proves the wait.

#[path = "../../target/stdpal/rust-src/library/std/src/sys/pipe/reemplazo_wait.rs"]
mod reemplazo_wait;
pub(crate) use reemplazo_wait::{until_ready, write_error};
