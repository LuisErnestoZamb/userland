#[path = "../../target/stdpal/rust-src/library/std/src/sys/pipe/reemplazo.rs"]
pub mod reemplazo;
#[path = "../../target/stdpal/rust-src/library/std/src/sys/pipe/reemplazo_wait.rs"]
mod reemplazo_wait;
pub(crate) use reemplazo_wait::{until_ready, write_error};
