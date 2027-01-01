//! The `sys` shape the backend is written against, over the generated files.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

#[path = "../target/stdpal/rust-src/library/std/src/sys/io/error/reemplazo.rs"]
pub mod error;

pub mod pipe;
pub mod process;

/// The backend only asks a file for its descriptor; `run.py` pins the accessor of
/// the real one.
pub mod fs {
    #[derive(Debug)]
    pub struct File(pub u64);

    impl File {
        pub fn fd(&self) -> u64 {
            self.0
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            crate::kernel(|k| k.close_file(self.0));
        }
    }
}

pub fn unsupported<T>() -> std::io::Result<T> {
    Err(std::io::ErrorKind::Unsupported.into())
}
