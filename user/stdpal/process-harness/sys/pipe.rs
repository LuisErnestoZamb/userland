#[path = "../../target/stdpal/rust-src/library/std/src/sys/pipe/reemplazo.rs"]
pub mod reemplazo;
#[path = "../../target/stdpal/rust-src/library/std/src/sys/pipe/reemplazo_wait.rs"]
mod reemplazo_wait;
pub use reemplazo::{Pipe, pipe, read_both};
