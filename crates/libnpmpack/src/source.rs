//! Resolve pack arguments before running any directory lifecycle scripts.
use super::{Options, Package};
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::Value;
use std::{
    io::{self, Write},
    path::Path,
};

pub enum Source {
    Directory(Package),
    #[non_exhaustive]
    Tarball {
        bytes: Vec<u8>,
        contents: Value,
    },
}

fn tarball(bytes: Vec<u8>, expected: Option<&Value>) -> Result<Source, String> {
    let contents = super::inspect(&bytes).map_err(|e| format!("ETAR: {e}"))?;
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
    let bytes = modpkg_pacote::git::tarball_with_pack(config, resolved, |dir| {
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

impl Source {
    pub fn load(
        root: &str,
        base: &Path,
        config: &Config,
        registry_download: impl FnOnce(&Config, &str, &str, &str) -> io::Result<(String, Vec<u8>)>,
    ) -> Result<Self, String> {
        let spec = npa(root, base).map_err(|e| e.to_string())?;
        let package = match spec.kind {
            Kind::Directory => Source::Directory(
                Package::load_directory(
                    Path::new(&spec.fetch_spec.ok_or("EUSAGE: missing directory")?),
                    true,
                )
                .map_err(|e| e.to_string())?,
            ),
            Kind::File => {
                match config.get("allow-file") {
                    Some("none") => return Err("EALLOWFILE: Fetching packages of type \"file\" have been disabled".into()),
                    Some("root") => return Err("EALLOWFILE: Fetching non-root packages of type \"file\" have been disabled".into()),
                    _ => {}
                }
                let path = spec.fetch_spec.ok_or("EUSAGE: missing tarball path")?;
                if !std::fs::symlink_metadata(&path)
                    .map_err(|e| e.to_string())?
                    .is_file()
                {
                    return Err("Expected regular tarball file".into());
                }
                tarball(std::fs::read(path).map_err(|e| e.to_string())?, None)?
            }
            Kind::Range | Kind::Version | Kind::Tag | Kind::Alias => {
                // Both release policy and credentials follow the registry
                // target, even when the alias uses an exempt scope.
                let spec = spec.sub_spec.as_deref().unwrap_or(&spec);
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
                let resolved = modpkg_pacote::git::resolve(config, &spec)?;
                if !modpkg_pacote::git::matches_origin(&spec, &resolved) {
                    return Err("EINVALIDGIT: mismatched repository or commit".into());
                }
                git_archive(config, &resolved).map_err(|e| e.to_string())?
            }
            _ => {
                return Err(
                    "ENOTSUP: expected a local directory, tarball, Git or registry package".into(),
                );
            }
        };
        Ok(package)
    }

    pub fn pack(
        self,
        options: &Options,
        workspace_paths: &[std::path::PathBuf],
    ) -> Result<Value, String> {
        Ok(match self {
            Source::Directory(package) => package
                .pack_workspaces(options, workspace_paths)
                .map_err(|e| e.to_string())?,
            Source::Tarball { bytes, contents } => {
                if !options.dry_run {
                    let filename = contents["filename"]
                        .as_str()
                        .ok_or("Invalid tarball filename")?;
                    let mut file = tempfile::NamedTempFile::new_in(&options.destination)
                        .map_err(|e| e.to_string())?;
                    file.write_all(&bytes).map_err(|e| e.to_string())?;
                    file.persist(options.destination.join(filename))
                        .map_err(|e| e.to_string())?;
                }
                contents
            }
        })
    }
}
