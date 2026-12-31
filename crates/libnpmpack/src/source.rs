//! Resolve pack arguments before running any directory lifecycle scripts.
use super::{Options, PackReporter, Package};
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, PackageSpec, npa};
use serde_json::Value;
use std::{io, path::Path};

pub enum Source {
    Directory(Package),
    #[non_exhaustive]
    Tarball {
        bytes: Vec<u8>,
        contents: Value,
    },
}

fn tarball(bytes: Vec<u8>, expected: Option<&Value>) -> Result<Source, String> {
    let contents = if expected.is_some() {
        super::inspect(&bytes)
    } else {
        super::inspect::inspect_local(&bytes)
    }
    .map_err(|error| {
        if error
            .get_ref()
            .is_some_and(|e| e.is::<super::inspect::LocalManifestError>())
        {
            return error.to_string();
        }
        let code = modpkg_pacote::archive_error_code(&error);
        format!("{code}: {error}")
    })?;
    if let Some(expected) = expected
        && (expected["name"] != contents["name"] || expected["version"] != contents["version"])
    {
        return Err(
            "EMANIFESTMISMATCH: downloaded tarball does not match registry metadata".into(),
        );
    }
    Ok(Source::Tarball { bytes, contents })
}

// Git tracks files that npm excludes, including .npmrc. Repack the verified
// commit with npm-packlist and never execute repository lifecycle scripts.
fn git_archive(config: &Config, resolved: &str) -> io::Result<Source> {
    // A package extraction would rename .gitignore before npm-packlist
    // can apply its own precedence rules. Pack the checked tree directly.
    let mut contents = None;
    let bytes = modpkg_pacote::git::tarball_for_pack(config, resolved, |dir| {
        let options = Options {
            destination: dir.into(),
            dry_run: true,
            ignore_scripts: true,
            foreground: false,
            workspace_prefix: None,
            global_ignore_file: None,
        };
        let archive = Package::load(dir)?.archive(&options, &[])?;
        contents = Some(archive.contents);
        Ok(archive.data)
    })?;
    Ok(Source::Tarball {
        bytes,
        contents: contents.ok_or_else(|| io::Error::other("missing Git archive metadata"))?,
    })
}

// npm reports the failing open path, including package.json when the
// requested directory itself does not exist.
fn local_error(path: &Path, error: io::Error, manifest: bool) -> String {
    use std::io::ErrorKind;
    let (code, reason) = match error.kind() {
        ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        ErrorKind::IsADirectory if manifest => {
            return modpkg_package_json::MANIFEST_IS_DIRECTORY.into();
        }
        ErrorKind::IsADirectory => return "EISDIR: illegal operation on a directory, read".into(),
        _ => return error.to_string(),
    };
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let path = if manifest {
        path.join("package.json")
    } else {
        path
    };
    let message = format!("{code}: {reason}, open '{}'", path.display());
    if manifest {
        format!("{code}: Could not read package.json: Error: {message}")
    } else {
        message
    }
}

impl Source {
    pub fn load(
        root: &str,
        base: &Path,
        config: &Config,
        registry_download: impl FnOnce(&Config, &str, &str, &str) -> io::Result<(String, Vec<u8>)>,
    ) -> Result<Self, String> {
        let spec = npa(root, base).map_err(|e| e.to_string())?;
        Self::load_spec(&spec, config, registry_download)
    }

    /// Resolve an argument already parsed by the caller. The CLI needs
    /// the original npa error code before resolving any package contents.
    pub fn load_spec(
        spec: &PackageSpec,
        config: &Config,
        registry_download: impl FnOnce(&Config, &str, &str, &str) -> io::Result<(String, Vec<u8>)>,
    ) -> Result<Self, String> {
        let package = match spec.kind {
            Kind::Directory => {
                let path = Path::new(
                    spec.fetch_spec
                        .as_deref()
                        .ok_or("EUSAGE: missing directory")?,
                );
                Source::Directory(
                    Package::load_directory(path, true)
                        .map_err(|error| local_error(path, error, true))?,
                )
            }
            Kind::File => {
                match config.get("allow-file") {
                    Some("none") => return Err("EALLOWFILE: Fetching packages of type \"file\" have been disabled".into()),
                    Some("root") => return Err("EALLOWFILE: Fetching non-root packages of type \"file\" have been disabled".into()),
                    _ => {}
                }
                let path = Path::new(
                    spec.fetch_spec
                        .as_deref()
                        .ok_or("EUSAGE: missing tarball path")?,
                );
                let metadata = std::fs::symlink_metadata(path)
                    .map_err(|error| local_error(path, error, false))?;
                if metadata.is_dir() {
                    let error = io::ErrorKind::IsADirectory.into();
                    return Err(local_error(path, error, false));
                }
                if !metadata.is_file() {
                    return Err("Expected regular tarball file".into());
                }
                tarball(
                    std::fs::read(path).map_err(|error| local_error(path, error, false))?,
                    None,
                )?
            }
            Kind::Range | Kind::Version | Kind::Tag | Kind::Alias => {
                // Both release policy and credentials follow the registry
                // target, even when the alias uses an exempt scope.
                let spec = spec.sub_spec.as_deref().unwrap_or(spec);
                let name = spec
                    .name
                    .as_deref()
                    .ok_or("EUSAGE: expected registry package name")?;
                let manifest = modpkg_pacote::registry::manifest(config, name, &spec.raw_spec)?;
                let url = manifest["resolved"].as_str().ok_or("Missing tarball URL")?;
                let sri = manifest["integrity"].as_str().ok_or("Missing integrity")?;
                let (_, bytes) =
                    registry_download(config, name, url, sri).map_err(|e| e.to_string())?;
                tarball(bytes, Some(&manifest))?
            }
            Kind::Git => {
                // libnpmpack sets _isRoot for manifest lookup only. The
                // subsequent Git tarball request has no such exemption.
                match config.get("allow-git") {
                    Some("all") => {}
                    Some("root") => {
                        return Err(
                            "EALLOWGIT: Fetching non-root packages of type \"git\" have been disabled"
                                .into(),
                        );
                    }
                    _ => {
                        return Err(
                            "EALLOWGIT: Fetching packages of type \"git\" have been disabled"
                                .into(),
                        );
                    }
                }
                let resolved = modpkg_pacote::git::resolve(config, spec)?;
                if !modpkg_pacote::git::matches_origin(spec, &resolved) {
                    return Err("EINVALIDGIT: mismatched repository or commit".into());
                }
                git_archive(config, &resolved).map_err(|e| e.to_string())?
            }
            Kind::Remote => {
                // The manifest is a root lookup but the tarball is a second,
                // non-root request. Check its policy before any network I/O.
                match config.get("allow-remote") {
                    Some("all") => {}
                    Some("root") => {
                        return Err(
                            "EALLOWREMOTE: Fetching non-root packages of type \"remote\" have been disabled"
                                .into(),
                        );
                    }
                    _ => {
                        return Err(
                            "EALLOWREMOTE: Fetching packages of type \"remote\" have been disabled"
                                .into(),
                        );
                    }
                }
                // FileFetcher computes integrity from the response, never
                // from package.json. Reopen only that verified content.
                let manifest = modpkg_pacote::remote::manifest(config, spec)?;
                let resolved = manifest["resolved"].as_str().ok_or("Missing tarball URL")?;
                if !modpkg_pacote::remote::matches_origin(spec, resolved) {
                    return Err("ERESOLVED: mismatched remote tarball URL".into());
                }
                let sri = manifest["integrity"].as_str().ok_or("Missing integrity")?;
                let bytes = modpkg_pacote::remote::tarball(config, resolved, sri)
                    .map_err(|e| e.to_string())?;
                tarball(bytes, Some(&manifest))?
            }
        };
        Ok(package)
    }

    pub fn pack(
        self,
        options: &Options,
        workspace_paths: &[std::path::PathBuf],
    ) -> Result<Value, String> {
        self.pack_with_reporter(options, workspace_paths, PackReporter::default())
    }

    /// npm/cli pack.js reports the identity from the argument preflight,
    /// but libnpmpack reads its own manifest after previous package hooks.
    pub fn pack_after_hooks(
        self,
        options: &Options,
        workspace_paths: &[std::path::PathBuf],
        reporter: PackReporter<'_>,
    ) -> Result<Value, String> {
        let Self::Directory(original) = self else {
            return self.pack_with_reporter(options, workspace_paths, reporter);
        };
        let read_error = |e| local_error(&original.root, e, true);
        let root = original.root.canonicalize().map_err(read_error)?;
        if root != original.root {
            return Err("Package directory changed during pack".into());
        }
        let explicit = !workspace_paths.contains(&root);
        let mut current = Package::load_canonical(root, explicit).map_err(read_error)?;
        let filename = original.filename();
        current.script_notice = original.script_notice;
        current.script_context = original.script_context;
        let package = Self::Directory(current);
        let mut contents = package.pack_with_reporter(options, workspace_paths, reporter)?;
        contents["id"] = format!("{}@{}", original.name, original.version).into();
        contents["name"] = original.name.into();
        contents["version"] = original.version.into();
        contents["filename"] = filename.into();
        Ok(contents)
    }

    /// Share a command-scoped reporter across multiple local packages.
    pub fn pack_with_reporter(
        self,
        options: &Options,
        workspace_paths: &[std::path::PathBuf],
        reporter: PackReporter<'_>,
    ) -> Result<Value, String> {
        Ok(match self {
            Source::Directory(package) => package
                .build_archive(options, workspace_paths, super::Output::Pack, reporter)
                .map(|archive| archive.contents)
                .map_err(|e| e.to_string())?,
            Source::Tarball { bytes, contents } => {
                if !options.dry_run {
                    let filename = contents["filename"]
                        .as_str()
                        .ok_or("Invalid tarball filename")?;
                    super::write_tarball(&options.destination, filename, &bytes)
                        .map_err(|e| e.to_string())?;
                }
                contents
            }
        })
    }
}
