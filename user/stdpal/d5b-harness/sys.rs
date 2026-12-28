//! The `sys` shape the backends are written against, over the generated files.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

pub mod args;
pub mod fs;
pub mod random;
pub mod time;

pub fn unsupported<T>() -> std::io::Result<T> {
    Err(std::io::ErrorKind::Unsupported.into())
}
