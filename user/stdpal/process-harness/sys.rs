//! The `sys` shape the backend is written against, over the generated files.

#[path = "../target/stdpal/rust-src/library/std/src/sys/reemplazo.rs"]
pub mod reemplazo;

#[path = "../target/stdpal/rust-src/library/std/src/sys/io/error/reemplazo.rs"]
pub mod error;

pub mod pipe;
pub mod process;

/// The current directory of the parent.
pub mod paths {
    pub fn current() -> std::path::PathBuf {
        crate::kernel(|k| k.current.clone().unwrap_or_else(|| "/".into()))
    }
}

/// The backend only asks a file for its descriptor; `run.py` pins the accessor of
/// the real one. `d5b-harness` proves what the real ones do with a path.
pub mod fs {
    use std::io::Result;
    use std::path::{Path, PathBuf};

    /// Of the directories `/` and `/dir`.
    pub fn canonicalize(path: &Path) -> Result<PathBuf> {
        match path.to_str() {
            Some("/" | "/dir/..") => Ok("/".into()),
            Some("/dir") => Ok("/dir".into()),
            _ => Err(std::io::ErrorKind::NotFound.into()),
        }
    }

    pub fn program_path(path: &Path) -> Result<Vec<u8>> {
        Ok(Path::new("/")
            .join(path)
            .into_os_string()
            .into_encoded_bytes())
    }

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
