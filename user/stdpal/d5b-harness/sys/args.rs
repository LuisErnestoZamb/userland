pub mod common {
    use std::ffi::OsString;

    pub struct Args(pub Vec<OsString>);

    impl Args {
        pub fn new(args: Vec<OsString>) -> Self {
            Args(args)
        }
    }
}

#[path = "../../target/stdpal/rust-src/library/std/src/sys/args/reemplazo.rs"]
pub mod reemplazo;
