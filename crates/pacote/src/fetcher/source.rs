//! Native counterpart of the overridable methods in pacote/lib/fetcher.js.
//! Policy checks are applied by the caller before a concrete source is opened.
use super::{Fetcher, InstallConfig, InstallOptions};
use crate::{FileFetcher, RegistryFetcher};
use modpkg_npm_package_arg::{Kind, PackageSpec};
use serde_json::Value;
use std::{borrow::Cow, path::Path};

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Version => "version",
        Kind::Range => "range",
        Kind::Tag => "tag",
        Kind::Alias => "alias",
        Kind::Git => "git",
        Kind::File => "file",
        Kind::Directory => "directory",
        Kind::Remote => "remote",
    }
}

impl<'a> Fetcher<'a> {
    /// Verify a host's serialized request before dispatch. A caller-supplied
    /// type must never override the type determined by npm-package-arg.
    pub fn get_preparsed(spec: &'a PackageSpec, reported: &str) -> Result<Self, String> {
        let actual = kind_name(spec.kind);
        if reported != actual {
            let known = [
                Kind::Version,
                Kind::Range,
                Kind::Tag,
                Kind::Alias,
                Kind::Git,
                Kind::File,
                Kind::Directory,
                Kind::Remote,
            ];
            if known.into_iter().any(|kind| kind_name(kind) == reported) {
                return Err(format!(
                    "Wrong spec type ({reported}) for parsed {actual} request"
                ));
            }
            return Err(format!("Unknown spec type: {reported}"));
        }
        Ok(Self::get(spec))
    }
}

pub trait FetchSource {
    const NAME: &'static str;
    const TYPES: &'static [&'static str] = &[];

    fn check_type(spec: &PackageSpec) -> Result<(), String> {
        let kind = kind_name(spec.kind);
        if Self::TYPES.is_empty() || Self::TYPES.contains(&kind) {
            return Ok(());
        }
        Err(format!(
            "Wrong spec type ({kind}) for {}. Supported types: {}",
            Self::NAME,
            Self::TYPES.join(", ")
        ))
    }

    fn unsupported() -> String {
        format!("not implemented in this fetcher type: {}", Self::NAME)
    }

    fn resolve(&mut self) -> Result<&str, String> {
        Err(Self::unsupported())
    }

    fn manifest(&mut self) -> Result<Value, String> {
        Err(Self::unsupported())
    }

    fn packument(&mut self, _tag: &str) -> Result<Value, String> {
        Err(Self::unsupported())
    }

    fn tarball(&mut self) -> Result<Cow<'_, [u8]>, String> {
        Err(Self::unsupported())
    }

    fn extract(&mut self, _dest: &Path) -> Result<Value, String> {
        Err(Self::unsupported())
    }
}

/// Common request state for host implementations. A pre-resolved location
/// can be inspected without authorizing any fetch or filesystem operations.
pub struct FetcherBase<'a> {
    pub spec: &'a PackageSpec,
    pub config: InstallConfig,
    pub resolved: Option<String>,
}

impl<'a> FetcherBase<'a> {
    pub fn new(
        spec: &'a PackageSpec,
        cache: &Path,
        options: Option<InstallOptions<'_>>,
    ) -> Result<Self, String> {
        let options = options.ok_or("options object is required")?;
        Ok(Self {
            spec,
            config: InstallConfig::new(cache, options),
            resolved: None,
        })
    }
}

impl FetchSource for FetcherBase<'_> {
    const NAME: &'static str = "FetcherBase";

    fn resolve(&mut self) -> Result<&str, String> {
        self.resolved
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(Self::unsupported)
    }
}

impl FetchSource for FileFetcher {
    const NAME: &'static str = "FileFetcher";
    const TYPES: &'static [&'static str] = &["file"];

    fn resolve(&mut self) -> Result<&str, String> {
        Ok(FileFetcher::resolve(self))
    }

    fn manifest(&mut self) -> Result<Value, String> {
        Ok(FileFetcher::manifest(self).clone())
    }

    fn packument(&mut self, tag: &str) -> Result<Value, String> {
        FileFetcher::packument(self, tag)
    }

    fn tarball(&mut self) -> Result<Cow<'_, [u8]>, String> {
        Ok(Cow::Borrowed(FileFetcher::tarball(self)))
    }

    fn extract(&mut self, dest: &Path) -> Result<Value, String> {
        FileFetcher::extract(self, dest).map_err(|e| e.to_string())
    }
}

impl FetchSource for RegistryFetcher<'_> {
    const NAME: &'static str = "RegistryFetcher";
    const TYPES: &'static [&'static str] = &["version", "range", "tag"];

    fn resolve(&mut self) -> Result<&str, String> {
        RegistryFetcher::resolve(self)
    }

    fn manifest(&mut self) -> Result<Value, String> {
        RegistryFetcher::manifest(self).cloned()
    }

    fn packument(&mut self, _tag: &str) -> Result<Value, String> {
        RegistryFetcher::packument(self).cloned()
    }

    fn tarball(&mut self) -> Result<Cow<'_, [u8]>, String> {
        RegistryFetcher::tarball(self).map(Cow::Owned)
    }

    fn extract(&mut self, dest: &Path) -> Result<Value, String> {
        RegistryFetcher::extract(self, dest)
    }
}
