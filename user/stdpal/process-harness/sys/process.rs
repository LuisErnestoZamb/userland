#[path = "../../target/stdpal/rust-src/library/std/src/sys/process/reemplazo.rs"]
pub mod reemplazo;

/// A stand-in for `sys/process/env.rs`, whose stability attributes only build
/// inside `std`.
pub mod env {
    use super::reemplazo::EnvKey;
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};

    #[derive(Debug, Default)]
    pub struct CommandEnv {
        clear: bool,
        vars: BTreeMap<EnvKey, Option<OsString>>,
    }

    impl CommandEnv {
        pub fn is_unchanged(&self) -> bool {
            !self.clear && self.vars.is_empty()
        }

        pub fn does_clear(&self) -> bool {
            self.clear
        }

        pub fn clear(&mut self) {
            self.clear = true;
        }

        pub fn set(&mut self, key: &OsStr, value: &OsStr) {
            self.vars.insert(key.into(), Some(value.into()));
        }

        pub fn iter(&self) -> CommandEnvs<'_> {
            CommandEnvs(self.vars.iter())
        }

        pub fn capture(&self) -> BTreeMap<EnvKey, OsString> {
            unimplemented!("upstream code, not under test")
        }
    }

    pub struct CommandEnvs<'a>(std::collections::btree_map::Iter<'a, EnvKey, Option<OsString>>);

    impl<'a> Iterator for CommandEnvs<'a> {
        type Item = (&'a OsStr, Option<&'a OsStr>);

        fn next(&mut self) -> Option<Self::Item> {
            self.0
                .next()
                .map(|(key, value)| (key.as_ref(), value.as_deref()))
        }
    }

    pub struct CommandResolvedEnvs;

    impl CommandResolvedEnvs {
        pub fn new(_: BTreeMap<EnvKey, OsString>) -> Self {
            CommandResolvedEnvs
        }
    }
}
