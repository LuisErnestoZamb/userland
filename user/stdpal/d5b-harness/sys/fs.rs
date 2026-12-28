/// Stand-ins for `sys/fs/common.rs`, which the backend re-exports.
pub mod common {
    pub struct Dir;
    pub struct ExtraHomeDirs;
    pub struct ExtraMediaDirs;

    pub fn copy(_: &std::path::Path, _: &std::path::Path) -> std::io::Result<u64> {
        unimplemented!("upstream code, not under test")
    }

    pub fn exists(_: &std::path::Path) -> std::io::Result<bool> {
        unimplemented!("upstream code, not under test")
    }
}

#[allow(unused_imports)]
#[path = "../../target/stdpal/rust-src/library/std/src/sys/fs/reemplazo.rs"]
pub mod reemplazo;
