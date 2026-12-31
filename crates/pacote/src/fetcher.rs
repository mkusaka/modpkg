//! Dispatch from pacote/lib/fetcher.js. Selection is pure. Callers apply
//! source permissions in context before opening any local or remote source.
mod source;
mod stream;
use modpkg_npm_package_arg::{Kind, PackageSpec};
pub use source::{FetchSource, FetcherBase};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};
pub use stream::{TarballError, tarball_stream, tarball_stream_with_preference};

pub enum Fetcher<'a> {
    Registry(&'a PackageSpec),
    File(&'a PackageSpec),
    Directory(&'a PackageSpec),
    Git(&'a PackageSpec),
    Remote(&'a PackageSpec),
}
impl<'a> Fetcher<'a> {
    /// Apply source permissions before opening the selected fetcher. The
    /// caller identifies trusted root requests. Omission means transitive.
    pub fn get_with_policy(
        spec: &'a PackageSpec,
        config: &modpkg_config::Config,
        is_root: Option<bool>,
    ) -> Result<Self, &'static str> {
        let fetcher = Self::get(spec);
        let (key, denied) = match &fetcher {
            Self::Git(_) => ("allow-git", "EALLOWGIT"),
            Self::Remote(_) => ("allow-remote", "EALLOWREMOTE"),
            Self::File(_) => ("allow-file", "EALLOWFILE"),
            Self::Directory(_) => ("allow-directory", "EALLOWDIRECTORY"),
            Self::Registry(_) => ("allow-registry", "EALLOWREGISTRY"),
        };
        match config.get(key) {
            None | Some("all") => Ok(fetcher),
            Some("root") if is_root == Some(true) => Ok(fetcher),
            _ => Err(denied),
        }
    }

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

/// Compatibility metadata for consumers inspecting pacote preparation
/// options. Mod never spawns a package manager from these values.
#[derive(Default)]
pub struct InstallOptions<'a> {
    pub npm_bin: Option<&'a str>,
    pub npm_install_cmd: Option<&'a [&'a str]>,
    pub npm_cli_config: Option<&'a [&'a str]>,
    pub before: Option<&'a str>,
    pub prefer_offline: bool,
    pub prefer_online: bool,
    pub offline: bool,
}

pub struct InstallConfig {
    pub cache: PathBuf,
    pub npm_bin: String,
    pub npm_install_cmd: Vec<String>,
    pub npm_cli_config: Vec<String>,
}

pub(crate) fn cache_path(cache: &Path) -> Cow<'_, Path> {
    if cache.as_os_str().is_empty() {
        Cow::Owned(crate::cache_dir::cache_dir().cacache)
    } else {
        Cow::Borrowed(cache)
    }
}

impl InstallConfig {
    pub fn new(cache: &Path, options: InstallOptions<'_>) -> Self {
        let cache = cache_path(cache).into_owned();
        let strings = |args: &[&str]| args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let npm_cli_config = if let Some(args) = options.npm_cli_config {
            strings(args)
        } else {
            // path.dirname of a filesystem root is the root itself.
            // Only a bare relative component has the implicit parent ".".
            let parent = cache.parent().unwrap_or(&cache);
            let root = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            let mut args = vec![
                format!("--cache={}", root.display()),
                format!("--prefer-offline={}", options.prefer_offline),
                format!("--prefer-online={}", options.prefer_online),
                format!("--offline={}", options.offline),
            ];
            if let Some(before) = options.before.filter(|s| !s.is_empty()) {
                args.push(format!("--before={before}"));
            }
            args.extend(strings(&[
                "--no-progress",
                "--no-save",
                "--no-audit",
                "--include=dev",
                "--include=peer",
                "--include=optional",
                "--no-package-lock-only",
                "--no-dry-run",
                "--global=false",
            ]));
            args
        };
        Self {
            cache,
            npm_bin: options
                .npm_bin
                .filter(|s| !s.is_empty())
                .unwrap_or("npm")
                .into(),
            npm_install_cmd: strings(options.npm_install_cmd.unwrap_or(&["install", "--force"])),
            npm_cli_config,
        }
    }
}
