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

        pub fn remove(&mut self, key: &OsStr) {
            self.vars.insert(key.into(), None);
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
            let mut all = BTreeMap::new();
            if !self.clear {
                let of_the_parent = crate::kernel(|k| k.variables.clone());
                all.extend(
                    of_the_parent
                        .iter()
                        .map(|(key, value)| (key.into(), value.into())),
                );
            }
            for (key, value) in &self.vars {
                match value {
                    Some(value) => all.insert(key.clone(), value.clone()),
                    None => all.remove(key),
                };
            }
            all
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
