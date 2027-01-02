/// Stand-ins for `sys/fs/common.rs`, which the backend re-exports, but for
/// `remove_dir_all`: that is upstream's own text, which `run.py` takes out of it.
pub mod common {
    use super::public as fs;
    use std::io;
    use std::path::Path;

    pub struct Dir;
    pub struct ExtraHomeDirs;
    pub struct ExtraMediaDirs;

    pub fn copy(_: &Path, _: &Path) -> io::Result<u64> {
        unimplemented!("upstream code, not under test")
    }

    pub fn exists(_: &Path) -> io::Result<bool> {
        unimplemented!("upstream code, not under test")
    }

    /// As `sys/helpers/mod.rs` has it.
    fn ignore_notfound<T>(result: io::Result<T>) -> io::Result<()> {
        match result {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(_) => Ok(()),
            Err(err) => Err(err),
        }
    }

    include!("../../target/d5b-harness/remove_dir_all.rs");
}

/// What `remove_dir_all` uses of `std::fs`, over the backend. The host would decode
/// the errno with a table of its own, so the kind is made here.
mod public {
    use super::reemplazo as backend;
    use crate::sys::error::decode_error_kind;
    use std::io::{Error, Result};
    use std::path::Path;

    fn decoded<T>(result: Result<T>) -> Result<T> {
        result.map_err(|error| match error.raw_os_error() {
            Some(raw) => Error::from(decode_error_kind(raw)),
            None => error,
        })
    }

    pub fn symlink_metadata(path: &Path) -> Result<backend::FileAttr> {
        decoded(backend::lstat(path))
    }

    pub fn read_dir(path: &Path) -> Result<impl Iterator<Item = Result<backend::DirEntry>>> {
        Ok(decoded(backend::readdir(path))?.map(decoded))
    }

    pub fn remove_file(path: &Path) -> Result<()> {
        decoded(backend::unlink(path))
    }

    pub fn remove_dir(path: &Path) -> Result<()> {
        decoded(backend::rmdir(path))
    }
}

#[allow(unused_imports)]
#[path = "../../target/stdpal/rust-src/library/std/src/sys/fs/reemplazo.rs"]
pub mod reemplazo;
pub use reemplazo::{canonicalize, stat as metadata};
