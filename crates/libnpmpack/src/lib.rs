//! Local directory packing from libnpmpack, pacote/lib/dir and npm/cli/lib/utils/tar.
mod header;
mod inspect;
mod source;
use flate2::{Compression, write::GzEncoder};
pub use inspect::{inspect, inspect_manifest};
use modpkg_package_json::PackageJson;
use modpkg_run_script::{RunOptions, run_script_pkg};
use serde_json::{Value, json};
pub use source::Source;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tar::{Builder, Header};

pub struct Options {
    pub dry_run: bool,
    pub destination: PathBuf,
    pub ignore_scripts: bool,
    pub foreground: bool,
    pub workspace_prefix: Option<PathBuf>,
    pub global_ignore_file: Option<PathBuf>,
}

pub struct Archive {
    pub contents: Value,
    pub manifest: Value,
    pub data: Vec<u8>,
}

pub struct Package {
    pub name: String,
    pub version: String,
    pub root: PathBuf,
    manifest: Value,
}

fn read_manifest(root: &Path) -> io::Result<PackageJson> {
    if !root.join("package.json").symlink_metadata()?.is_file() {
        return Err(io::Error::other("expected regular package.json"));
    }
    PackageJson::load(root).map_err(io::Error::other)
}

fn flat_name(name: &str) -> String {
    name.trim_start_matches('@').replace(['/', '\\'], "-")
}

impl Package {
    pub fn load(dir: &Path) -> io::Result<Self> {
        Self::load_directory(dir, false)
    }

    fn load_directory(dir: &Path, explicit_pack: bool) -> io::Result<Self> {
        let root = dir.canonicalize()?;
        let manifest = read_manifest(&root)?.content;
        let name = manifest["name"].as_str().unwrap_or_default();
        let version = manifest["version"].as_str().unwrap_or_default();
        // Explicit directory packing also supports unpublished names with
        // separators. Publication and downloaded manifests remain strict.
        let valid = |s: &str| modpkg_validate_npm_package_name::validate(s).valid_for_old_packages;
        let local_name = explicit_pack && name.contains(['/', '\\']) && valid(&flat_name(name));
        if !(valid(name) || local_name)
            || modpkg_node_semver::valid(version).is_none()
            || version.contains(['/', '\\', ':'])
        {
            return Err(io::Error::other(
                "Invalid package, must have name and version",
            ));
        }
        Ok(Self {
            name: name.into(),
            version: version.into(),
            root,
            manifest,
        })
    }

    pub fn filename(&self) -> String {
        format!("{}-{}.tgz", flat_name(&self.name), self.version)
    }

    fn lifecycle(
        &self,
        event: &str,
        pkg: &Value,
        options: &Options,
        integrity: Option<&str>,
    ) -> io::Result<()> {
        if options.ignore_scripts {
            return Ok(());
        }
        let mut opts = RunOptions::new(&self.root, event);
        opts.inherit = options.foreground;
        if options.dry_run {
            opts.env.insert("npm_config_dry_run".into(), "true".into());
        }
        opts.env.insert(
            "npm_package_resolved".into(),
            self.root.to_string_lossy().into_owned(),
        );
        if let Some(sri) = integrity {
            opts.env
                .insert("npm_package_integrity".into(), sri.to_owned());
        }
        let out = run_script_pkg(&opts, pkg)?;
        if out.code != 0 {
            return Err(io::Error::other(format!(
                "{event} failed with code {}: {}",
                out.code,
                String::from_utf8_lossy(&out.stderr)
            )));
        }
        Ok(())
    }

    pub fn pack(&self, options: &Options) -> io::Result<Value> {
        self.pack_workspaces(options, &[])
    }

    pub fn pack_workspaces(&self, options: &Options, workspaces: &[PathBuf]) -> io::Result<Value> {
        Ok(self
            .build_archive(options, workspaces, !options.dry_run)?
            .contents)
    }

    /// Return the exact bytes covered by the integrity metadata without writing a tarball.
    pub fn archive(&self, options: &Options, workspaces: &[PathBuf]) -> io::Result<Archive> {
        self.build_archive(options, workspaces, false)
    }

    fn build_archive(
        &self,
        options: &Options,
        workspaces: &[PathBuf],
        write: bool,
    ) -> io::Result<Archive> {
        modpkg_npm_packlist::check_bundle_overrides(&self.root, &self.manifest)?;
        self.lifecycle("prepack", &self.manifest, options, None)?;
        self.lifecycle(
            "prepare",
            &read_manifest(&self.root)?.content,
            options,
            None,
        )?;
        let mut current = read_manifest(&self.root)?;
        let list = modpkg_npm_packlist::packlist_for_workspace(
            &self.root,
            &current.content,
            options.global_ignore_file.as_deref(),
            options.workspace_prefix.as_deref(),
        )?;
        let bins = modpkg_npm_packlist::bins(&current.content);
        let strip = current
            .content
            .as_object_mut()
            .and_then(|p| p.shift_remove("patchedDependencies"))
            .is_some();
        let mut tar = Builder::new(GzEncoder::new(Vec::new(), Compression::best()));
        let mut files = Vec::new();
        let mut bundled = Vec::new();
        let mut unpacked = 0usize;
        let filename = self.filename();
        let dest = options.destination.join(&filename);
        for path in list {
            let source = self.root.join(&path);
            if source == dest
                || workspaces.iter().any(|ws| {
                    ws != &self.root && ws.starts_with(&self.root) && source.starts_with(ws)
                })
            {
                continue;
            }
            if let Some(relative) = path.strip_prefix("node_modules/") {
                let mut parts = relative.split('/');
                if let Some(first) = parts.next() {
                    let name = if first.starts_with('@') {
                        format!("{first}/{}", parts.next().unwrap_or_default())
                    } else {
                        first.to_owned()
                    };
                    if !bundled.contains(&name) {
                        bundled.push(name)
                    }
                }
            }
            let meta = source.symlink_metadata()?;
            if !meta.is_file() || !source.canonicalize()?.starts_with(&self.root) {
                return Err(io::Error::other("pack input changed during traversal"));
            }
            let data = if path == "package.json" && strip {
                current.render().map_err(io::Error::other)?.into_bytes()
            } else {
                fs::read(&source)?
            };
            let mut mode = 0o644;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                mode |= meta.permissions().mode() & 0o111;
            }
            if bins.contains(&path) {
                mode |= 0o111;
            }
            let target = Path::new("package").join(&path);
            match header::portable(&target, mode, data.len() as u64) {
                Ok(header) => tar.append(&header, data.as_slice())?,
                Err(_) => {
                    // Preserve extended path support for names beyond USTAR limits.
                    let mut header = Header::new_ustar();
                    header.set_mode(mode);
                    header.set_size(data.len() as u64);
                    header.set_mtime(499_162_500);
                    header.set_entry_type(tar::EntryType::Regular);
                    tar.append_data(&mut header, &target, data.as_slice())?;
                }
            }
            unpacked += data.len();
            files.push(json!({"path":path,"size":data.len(),"mode":mode}));
        }
        let bytes = tar.into_inner()?.finish()?;
        let integrity = modpkg_ssri::from_data(&bytes, "sha512")?.to_string();
        let shasum = modpkg_ssri::from_data(&bytes, "sha1")?
            .digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if write {
            let mut temp = tempfile::NamedTempFile::new_in(&options.destination)?;
            temp.write_all(&bytes)?;
            temp.persist(&dest)?;
        }
        self.lifecycle("postpack", &self.manifest, options, Some(&integrity))?;
        files.sort_by_cached_key(|v| {
            let path = v["path"].as_str().unwrap_or_default();
            (path.starts_with(char::is_lowercase), path.to_lowercase())
        });
        Ok(Archive {
            manifest: current.content,
            contents: json!({"id":format!("{}@{}",self.name,self.version),"name":self.name,"version":self.version,
            "size":bytes.len(),"unpackedSize":unpacked,"shasum":shasum,"integrity":integrity,
            "filename":filename,"files":files,"entryCount":files.len(),"bundled":bundled}),
            data: bytes,
        })
    }
}
