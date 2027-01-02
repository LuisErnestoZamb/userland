//! The `sys` shape the backends are written against, over the generated files.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

#[path = "../target/stdpal/rust-src/library/std/src/sys/io/error/reemplazo.rs"]
pub mod error;

pub mod args;
pub mod env;
pub mod fs;
pub mod paths;
pub mod random;
pub mod time;

pub fn unsupported<T>() -> std::io::Result<T> {
    Err(std::io::ErrorKind::Unsupported.into())
}
