//! Local directory packing from libnpmpack, pacote/lib/dir and npm/cli/lib/utils/tar.
mod gzip;
mod header;
mod inspect;
mod order;
mod source;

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
use tar::Builder;

pub struct Options {
    pub dry_run: bool,
    pub destination: PathBuf,
    pub ignore_scripts: bool,
    pub foreground: bool,
    pub workspace_prefix: Option<PathBuf>,
    pub global_ignore_file: Option<PathBuf>,
}

// A pack command reads its complete packlist before replacing the output.
// Archive consumers such as publish never include the output by implication.
enum Output {
    Pack,
    // Repeated library calls must not recursively pack their own output.
    ReproduciblePack,
    Archive,
}

pub type PackWarning<'a> = &'a dyn Fn(&str, &str);
pub type ScriptEnvironment<'a> = dyn Fn(&mut std::collections::BTreeMap<String, String>) + 'a;

/// Command-scoped callbacks. Environment setup runs only for enabled hooks.
#[derive(Default)]
pub struct PackReporter<'a> {
    pub script_env: Option<&'a ScriptEnvironment<'a>>,
    pub script_notice: Option<&'a dyn Fn(&str)>,
    pub warning: Option<PackWarning<'a>>,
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
    pub script_notice: Option<fn(&str)>,
    script_context: Option<(&'static str, Option<PathBuf>)>,
    manifest: Value,
}

// libnpmpack writes with fs.promises.writeFile. Create new outputs with
// the process umask and preserve the ordinary permissions of replacements
// while keeping the archive write and publication separate.
fn write_tarball(dir: &Path, filename: &str, bytes: &[u8]) -> io::Result<()> {
    // npm resolves the output after prepack and prepare, which can create
    // the requested directory. A failed write must still prevent postpack.
    let directory = output_directory(dir, filename)?;
    let dir = directory.as_path();
    let dest = dir.join(filename);
    let existing = match dest.symlink_metadata() {
        Ok(meta) => Some(meta),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    if existing.as_ref().is_some_and(fs::Metadata::is_dir) {
        let path = std::path::absolute(&dest)?;
        let path = path.display();
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            format!("EISDIR: illegal operation on a directory, open '{path}'"),
        ));
    }
    #[cfg(unix)]
    let (mut temp, previous) = {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = tempfile::Builder::new();
        let mode = match existing {
            Some(meta) if meta.is_file() => Some(meta.permissions().mode() & 0o777),
            Some(_) => None,
            None => {
                builder.permissions(fs::Permissions::from_mode(0o666));
                None
            }
        };
        let previous = mode.map(fs::Permissions::from_mode);
        (builder.tempfile_in(dir)?, previous)
    };
    #[cfg(not(unix))]
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    #[cfg(unix)]
    if let Some(permissions) = previous {
        temp.as_file().set_permissions(permissions)?;
    }
    temp.persist(dest)?;
    Ok(())
}

fn output_directory(dir: &Path, filename: &str) -> io::Result<PathBuf> {
    use io::ErrorKind;
    // libnpmpack resolves the destination lexically before writeFile.
    // A missing component cancelled by ".." is never looked up.
    let dir = modpkg_npm_package_arg::node_resolve(dir)?;
    let kind = match dir.canonicalize() {
        Ok(directory) if directory.is_dir() => return Ok(directory),
        Ok(_) => ErrorKind::NotADirectory,
        Err(error) => match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => error.kind(),
            _ => return Err(error),
        },
    };
    let path = dir.join(filename);
    let message = if kind == ErrorKind::NotADirectory {
        "ENOTDIR: not a directory"
    } else {
        "ENOENT: no such file or directory"
    };
    let detail = format!("{message}, open '{}'", path.display());
    Err(io::Error::new(kind, detail))
}

fn read_manifest(root: &Path) -> io::Result<PackageJson> {
    let metadata = root.join("package.json").symlink_metadata()?;
    if metadata.is_dir() {
        return Err(io::ErrorKind::IsADirectory.into());
    }
    if !metadata.is_file() {
        return Err(io::Error::other("expected regular package.json"));
    }
    PackageJson::load_for_normalize(root).map_err(io::Error::other)
}

fn has_directory_bins(data: &Value) -> bool {
    if !data["directories"]["bin"].is_string() {
        return false;
    }
    // normalize.js selects binDir before normalizing an explicit bin.
    // Even an empty object or array suppresses the directory fallback.
    match &data["bin"] {
        Value::Null | Value::Bool(false) => true,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

fn flat_name(name: &str) -> String {
    name.trim_start_matches('@').replace(['/', '\\'], "-")
}

impl Package {
    pub fn load(dir: &Path) -> io::Result<Self> {
        Self::load_directory(dir, false)
    }

    /// Reify a local directory using the declared dependency key only
    /// when the manifest lacks a name. This does not enable pack scripts
    /// or change validation for explicit pack and publication requests.
    pub fn archive_for_install(dir: &Path, dependency: Option<&str>) -> io::Result<Vec<u8>> {
        let options = Options {
            destination: dir.into(),
            dry_run: true,
            ignore_scripts: true,
            foreground: false,
            workspace_prefix: None,
            global_ignore_file: None,
        };
        let root = dir.canonicalize()?;
        let manifest = read_manifest(&root)?.content;
        let package = Self::from_manifest(root, manifest, false, dependency)?;
        let archive = package.archive(&options, &[])?;
        Ok(archive.data)
    }

    fn load_directory(dir: &Path, explicit_pack: bool) -> io::Result<Self> {
        Self::load_canonical(dir.canonicalize()?, explicit_pack)
    }

    fn load_canonical(root: PathBuf, explicit_pack: bool) -> io::Result<Self> {
        let manifest = read_manifest(&root)?.content;
        // pacote.manifest normalizes bins for every argument before the
        // first prepack hook. Keep the raw fields for the subsequent packlist.
        PackageJson::validate_bin_declarations(&manifest).map_err(io::Error::other)?;
        Self::from_manifest(root, manifest, explicit_pack, None)
    }

    fn from_manifest(
        root: PathBuf,
        manifest: Value,
        explicit_pack: bool,
        dependency: Option<&str>,
    ) -> io::Result<Self> {
        let name = manifest
            .get("name")
            .map_or(dependency, Value::as_str)
            .unwrap_or_default();
        let version = manifest["version"].as_str().unwrap_or_default();
        // Explicit directory packing also supports unpublished names with
        // separators. Publication and downloaded manifests remain strict.
        let valid = |s: &str| modpkg_validate_npm_package_name::validate_legacy(s).is_ok();
        let valid_name =
            valid(name) || (explicit_pack && name.contains(['/', '\\']) && valid(&flat_name(name)));
        // A file: directory dependency is selected by its validated path.
        // It needs no release version for in-memory extraction. Explicit
        // packs still require one, and invalid declared versions never pass.
        let unversioned = dependency.is_some() && manifest.get("version").is_none();
        if !valid_name
            || (!unversioned && modpkg_node_semver::valid(version).is_none())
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
            script_notice: None,
            script_context: None,
            manifest,
        })
    }

    /// Preserve the invoking command and its chosen shell for all pack hooks.
    pub fn with_script_context(mut self, command: &'static str, shell: Option<PathBuf>) -> Self {
        self.script_context = Some((command, shell));
        self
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
        reporter: &PackReporter<'_>,
    ) -> io::Result<()> {
        if options.ignore_scripts {
            return Ok(());
        }
        let mut opts = RunOptions::new(&self.root, event);
        opts.inherit = options.foreground;
        if let Some(populate) = reporter.script_env
            && pkg["scripts"][event].is_string()
        {
            populate(&mut opts.env);
        }
        if let Some((command, shell)) = &self.script_context {
            opts.env.insert("npm_command".into(), (*command).into());
            opts.script_shell.clone_from(shell);
        }
        if options.dry_run {
            opts.env.insert("npm_config_dry_run".into(), "true".into());
        }
        // libnpmpack passes tarball metadata to postpack, while pacote
        // supplies the source directory for prepare. Neither adds these
        // fields to prepack's manifest environment.
        if event != "prepack" {
            let root = self.root.to_string_lossy();
            let resolved = root.strip_prefix(r"\\?\").unwrap_or(&root);
            opts.env
                .insert("npm_package_resolved".into(), resolved.into());
            if event == "postpack" {
                opts.env.insert(
                    "npm_package_from".into(),
                    format!("file:{}", resolved.replace('\\', "/")),
                );
            }
        }
        // DirFetcher supplies a null integrity before creating the tarball.
        // Node serializes the explicit null as "null" in the child environment.
        if event == "prepare" {
            opts.env.insert("npm_package_integrity".into(), "null".into());
        } else if let Some(sri) = integrity {
            opts.env
                .insert("npm_package_integrity".into(), sri.to_owned());
        }
        if let Some(notice) = reporter
            .script_notice
            .or_else(|| self.script_notice.as_ref().map(|f| f as &dyn Fn(&str)))
            && let Some(command) = modpkg_run_script::script_command(&opts, pkg)
        {
            let [title, line] = modpkg_run_script::command_banner(pkg, event, command, &[]);
            notice(&title);
            notice(&line);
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
            .build_archive(
                options,
                workspaces,
                Output::ReproduciblePack,
                PackReporter::default(),
            )?
            .contents)
    }

    /// Return the exact bytes covered by the integrity metadata without writing a tarball.
    pub fn archive(&self, options: &Options, workspaces: &[PathBuf]) -> io::Result<Archive> {
        self.build_archive(
            options,
            workspaces,
            Output::Archive,
            PackReporter::default(),
        )
    }

    fn build_archive(
        &self,
        options: &Options,
        workspaces: &[PathBuf],
        output: Output,
        reporter: PackReporter<'_>,
    ) -> io::Result<Archive> {
        modpkg_npm_packlist::check_bundle_overrides(&self.root, &self.manifest)?;
        // libnpmpack passes the same normalized manifest to both hooks.
        // The tarball fetch reads its own copy after prepack.
        let mut hooks;
        let scripts = &self.manifest["scripts"];
        let manifest = if !options.ignore_scripts
            && (scripts["prepack"].is_string() || scripts["postpack"].is_string())
        {
            hooks = PackageJson::create(&self.root);
            hooks.content = self.manifest.clone();
            hooks
                .normalize_steps(&["_attributes", "_id", "binDir"], None)
                .map_err(io::Error::other)?;
            &hooks.content
        } else {
            &self.manifest
        };
        self.lifecycle("prepack", manifest, options, None, &reporter)?;
        // pacote's DirFetcher caches the manifest used to run prepare.
        // The later packlist walk and package.json payload see hook edits,
        // but tarCreateOptions still marks the original bins executable.
        let mut prepared = read_manifest(&self.root)?;
        let directory_bins = has_directory_bins(&prepared.content);
        let prepare = !options.ignore_scripts && prepared.content["scripts"]["prepare"].is_string();
        // Skip the directory walk when there is no prepare hook. Non-string
        // declarations must still be validated before packing.
        let bin_step = if directory_bins && !prepare {
            "bin"
        } else {
            "binDir"
        };
        prepared
            .normalize_steps(&["_attributes", "_id", bin_step], None)
            .map_err(io::Error::other)?;
        // Directory bins populate the hook environment without granting
        // executable permissions to additional files in the tarball.
        let bins = if directory_bins {
            Vec::new()
        } else {
            modpkg_npm_packlist::bins(&prepared.content)
        };
        self.lifecycle("prepare", &prepared.content, options, None, &reporter)?;
        let mut current = read_manifest(&self.root)?;
        // A mixed pack request can add independent directory arguments
        // after the workspace expansion. Only selected members inherit
        // their workspace ancestors' ignore files.
        let workspace_prefix = options
            .workspace_prefix
            .as_deref()
            .filter(|_| workspaces.is_empty() || workspaces.contains(&self.root));
        // A directories.bin entry supplies required packlist paths. Only
        // explicit bin fields change archive modes. Preserve the on-disk
        // manifest for both payload bytes and lifecycle metadata.
        let mut expanded;
        let packlist_manifest = if !current.content["bin"].is_null()
            || !current.content["directories"]["bin"].is_null()
        {
            expanded = PackageJson::create(&self.root);
            expanded.content = current.content.clone();
            expanded
                .normalize_steps(&["binDir"], None)
                .map_err(io::Error::other)?;
            &expanded.content
        } else {
            &current.content
        };
        let mut report = modpkg_npm_packlist::packlist_report(
            &self.root,
            packlist_manifest,
            options.global_ignore_file.as_deref(),
            workspace_prefix,
            workspaces,
        )?;
        // PackWalker treats members as default exclusions at the workspace
        // root. A package's explicit files list can include member files.
        // An excluded directory is never walked by npm. Nested ignore
        // negations inside it cannot restore its files to the root archive.
        let excluded = if options.workspace_prefix.is_none() || !current.content["files"].is_array()
        {
            workspaces
        } else {
            &[]
        };
        if let Some(warn) = reporter.warning {
            for (code, message) in &report.warnings {
                warn(code, message);
            }
        }
        let list = std::mem::take(&mut report.files);
        let strip = current
            .content
            .as_object_mut()
            .and_then(|p| p.shift_remove("patchedDependencies"))
            .is_some();
        let mut tar = Builder::new(gzip::Encoder::new());
        let mut files = Vec::with_capacity(list.len());
        let mut unpacked = 0usize;
        let filename = self.filename();
        let dest = options.destination.join(&filename);
        for path in list {
            let source = self.root.join(&path);
            if (!matches!(output, Output::Pack) && source == dest)
                || excluded.iter().any(|ws| {
                    ws != &self.root && ws.starts_with(&self.root) && source.starts_with(ws)
                })
            {
                continue;
            }
            let source = report.source(&self.root, &path)?;
            #[cfg(unix)]
            let meta = source.symlink_metadata()?;
            let data = if path == "package.json" && strip {
                current
                    .render_for_pack()
                    .map_err(io::Error::other)?
                    .into_bytes()
            } else {
                fs::read(&source)?
            };
            #[cfg(not(unix))]
            let mut mode = 0o644;
            #[cfg(unix)]
            let mut mode = modpkg_pacote::dir::portable_file_mode(&meta);
            if bins.contains(&path) {
                mode |= 0o111;
            }
            header::append(&mut tar, &path, mode, &data)?;
            unpacked += data.len();
            files.push(inspect::listing_entry(path, data.len() as u64, Some(mode)));
        }
        let bytes = tar.into_inner()?.finish();
        let integrity = modpkg_ssri::from_data(&bytes, "sha512")?.to_string();
        let shasum = modpkg_ssri::from_data(&bytes, "sha1")?.hex_digest();
        if !matches!(output, Output::Archive) && !options.dry_run {
            write_tarball(&options.destination, &filename, &bytes)?;
        }
        self.lifecycle("postpack", manifest, options, Some(&integrity), &reporter)?;
        let mut contents = json!({
            "id":format!("{}@{}",self.name,self.version),"name":self.name,"version":self.version,
            "size":bytes.len(),"unpackedSize":unpacked,"shasum":shasum,"integrity":integrity,
            "filename":filename,
        });
        inspect::append_listing(&mut contents, files);
        Ok(Archive {
            manifest: current.content,
            contents,
            data: bytes,
        })
    }
}
