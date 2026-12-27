//! Dispatch from pacote/lib/fetcher.js. Selection is pure. Callers apply
//! source permissions in context before opening any local or remote source.
use modpkg_npm_package_arg::{Kind, PackageSpec};

pub enum Fetcher<'a> {
    Registry(&'a PackageSpec),
    File(&'a PackageSpec),
    Directory(&'a PackageSpec),
    Git(&'a PackageSpec),
    Remote(&'a PackageSpec),
}
impl<'a> Fetcher<'a> {
    pub fn get(spec: &'a PackageSpec) -> Self {
        match spec.kind {
            Kind::Git => Self::Git(spec),
            Kind::Remote => Self::Remote(spec),
            Kind::Directory => Self::Directory(spec),
            Kind::File => Self::File(spec),
            Kind::Alias | Kind::Range | Kind::Tag | Kind::Version => {
                Self::Registry(spec.sub_spec.as_deref().unwrap_or(spec))
            }
        }
    }
}
