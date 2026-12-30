//! The `sys` shape the backend is written against, over the generated files.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

pub mod pipe;

pub fn unsupported<T>() -> std::io::Result<T> {
    Err(std::io::ErrorKind::Unsupported.into())
}
