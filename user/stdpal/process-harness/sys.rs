//! The `sys` shape the backend is written against, over the generated files.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

#[path = "../target/stdpal/rust-src/library/std/src/sys/io/error/reemplazo.rs"]
pub mod error;

pub mod pipe;
pub mod process;

/// The backend only names this type.
pub mod fs {
    #[derive(Debug)]
    pub struct File;
}


pub fn unsupported<T>() -> std::io::Result<T> {
    Err(std::io::ErrorKind::Unsupported.into())
}
