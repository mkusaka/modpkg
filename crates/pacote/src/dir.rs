//! pacote/lib/dir.js. The caller supplies the tree's npm-packlist function
//! and lifecycle runner, avoiding a cycle between Arborist and pacote.
use flate2::{Compression, write::GzEncoder};
use modpkg_package_json::PackageJson;
use modpkg_ssri::Integrity;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    io::{self, Error, ErrorKind},
    path::{Path, PathBuf},
};
use tar::{Builder, Header};

/// node-tar mode-fix.js portable mode requires owner read/write and
/// removes group/other writes. Do not add read access for those classes
/// or carry special bits into a package archive.
#[cfg(unix)]
pub fn portable_file_mode(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    (meta.permissions().mode() & 0o755) | 0o600
}

pub type Packlist<'a> = dyn Fn(&Path, &Value, Option<&Path>) -> io::Result<Vec<String>> + 'a;
pub type Prepare<'a> = dyn Fn(&Path, &Value, Option<&str>, bool) -> io::Result<()> + 'a;

#[derive(Default)]
pub struct Options<'a> {
    pub packlist: Option<&'a Packlist<'a>>,
    /// Only a caller-approved prepare runner may execute lifecycle scripts.
    pub prepare: Option<&'a Prepare<'a>>,
    pub ignore_scripts: bool,
    pub foreground_scripts: bool,
    pub script_shell: Option<&'a str>,
    pub global_ignore_file: Option<&'a Path>,
    pub integrity: Option<&'a str>,
}

impl<'a> Options<'a> {
    pub fn require_packlist(&self) -> io::Result<&'a Packlist<'a>> {
        self.packlist.ok_or_else(|| {
            Error::other("DirFetcher requires either a tree or an Arborist constructor to pack")
        })
    }
}

pub struct TarCreateOptions<'a> {
    pub cwd: &'a Path,
    pub prefix: &'static str,
    pub portable: bool,
    pub gzip_level: u32,
    pub mtime: u64,
}

/// Match the declared bin after stripping one tar root.
pub fn is_package_bin(package: &Value, path: &str) -> bool {
    let relative = path
        .split_once('/')
        .filter(|(prefix, _)| !prefix.contains('\\'))
        .map_or(path, |(_, rest)| rest);
    match &package["bin"] {
        Value::String(bin) => !bin.is_empty() && bin == relative,
        Value::Array(bins) => bins.iter().any(|bin| bin.as_str() == Some(relative)),
        Value::Object(bins) => bins.values().any(|bin| bin.as_str() == Some(relative)),
        _ => false,
    }
}

impl TarCreateOptions<'_> {
    /// Packlist selects the entries. The tar filter adds executable bits.
    pub fn filter(&self, manifest: &Value, path: &str, mode: &mut u32) -> bool {
        if is_package_bin(manifest, path) {
            *mode |= 0o111;
        }
        true
    }
}

pub struct DirFetcher<'a> {
    root: PathBuf,
    package: Value,
    options: Options<'a>,
    allow_git_ignore: bool,
    // The manifest stays as read. A subsequent packument uses the
    // integrity of the last successfully generated and verified tarball.
    integrity: RefCell<Value>,
}

fn read_manifest(root: &Path, normalize: bool) -> io::Result<PackageJson> {
    let file = root.join("package.json");
    let meta = file
        .symlink_metadata()
        .map_err(|e| Error::new(e.kind(), format!("open '{}': {e}", file.display())))?;
    if meta.is_dir() {
        return Err(Error::new(
            ErrorKind::IsADirectory,
            modpkg_package_json::MANIFEST_IS_DIRECTORY,
        ));
    }
    if !meta.is_file() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "expected regular package.json",
        ));
    }
    // The final tar entry uses PackageJson.load, but the fetcher's
    // manifest and the package passed to packlist require content.
    if !normalize {
        return PackageJson::load(root).map_err(Error::other);
    }
    let mut manifest = PackageJson::load_for_normalize(root).map_err(Error::other)?;
    manifest.normalize().map_err(Error::other)?;
    Ok(manifest)
}

// Match node-tar write-entry.js: stream regular files and reject a
// changed length. tar::Builder does not check the declared size for us.
// Sizes are capped by the caller, so a one-byte lookahead is bounded.
fn append_source(
    tar: &mut Builder<impl io::Write>,
    header: &mut Header,
    entry: &str,
    source: impl io::Read,
) -> io::Result<()> {
    let mut input = source.take(header.size()? + 1);
    tar.append_data(header, entry, &mut input)?;
    match input.limit() {
        1 => Ok(()),
        0 => Err(Error::other("did not encounter expected EOF")),
        _ => Err(Error::new(
            ErrorKind::UnexpectedEof,
            "encountered unexpected EOF",
        )),
    }
}

impl<'a> DirFetcher<'a> {
    pub const TYPES: [&'static str; 1] = ["directory"];
    pub fn tar_create_options(root: &Path) -> TarCreateOptions<'_> {
        TarCreateOptions {
            cwd: root,
            prefix: "package/",
            portable: true,
            gzip_level: 9,
            mtime: 499_162_500,
        }
    }
    pub fn open(dir: &Path, from: &str, options: Options<'a>) -> io::Result<Self> {
        // npm-package-arg resolves dot segments before the first read.
        // Canonicalize separately below for validating packlist sources.
        let root = modpkg_npm_package_arg::node_resolve(dir)?;
        let pkg = read_manifest(&root, true)?;
        let mut package = pkg.content;
        // Fetcher parses the option before DirFetcher stringifies it for
        // metadata. Keep the original input for strict byte verification.
        let display = options
            .integrity
            .and_then(|s| modpkg_ssri::metadata::Metadata::parse(s, false))
            .map(|sri| sri.stringify(false, " "));
        package["_integrity"] = display.into();
        package["_resolved"] = root
            .to_str()
            .ok_or_else(|| Error::other("invalid package path"))?
            .into();
        package["_from"] = from.into();
        Ok(Self {
            root: root.canonicalize()?,
            integrity: RefCell::new(package["_integrity"].clone()),
            package,
            options,
            allow_git_ignore: false,
        })
    }

    /// Preserve .gitignore when the caller's packlist includes it.
    pub fn with_git_ignore(mut self, allow: bool) -> Self {
        self.allow_git_ignore = allow;
        self
    }

    pub fn manifest(&self) -> &Value {
        &self.package
    }
    pub fn packument(&self, tag: &str) -> Result<Value, String> {
        super::file::packument_with_integrity(&self.package, tag, &self.integrity.borrow())
    }
    pub fn tarball(&self) -> io::Result<Vec<u8>> {
        let bytes = self.pack_bytes()?;
        let declared = Value::from(self.options.integrity);
        let digest =
            super::registry::download_integrity(&bytes, &declared).map_err(Error::other)?;
        *self.integrity.borrow_mut() = Value::String(digest);
        Ok(bytes)
    }
    // GitFetcher owns its own integrity state and only needs the bytes.
    pub(super) fn pack_bytes(&self) -> io::Result<Vec<u8>> {
        let opts = &self.options;
        let list = opts.require_packlist()?;
        if !opts.ignore_scripts
            && self.package["scripts"]["prepare"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        {
            let run = opts.prepare.ok_or_else(|| {
                Error::new(
                    ErrorKind::PermissionDenied,
                    "prepare requires an authorized lifecycle runner",
                )
            })?;
            run(
                &self.root,
                &self.package,
                opts.script_shell.filter(|shell| !shell.is_empty()),
                opts.foreground_scripts,
            )?;
        }
        // Arborist.loadActual supplies npm-packlist with the normalized
        // package as it exists after prepare. Keep the tar manifest raw.
        let tree = read_manifest(&self.root, true)?;
        let files = list(&self.root, &tree.content, opts.global_ignore_file)?;
        // pacote/lib/dir.js builds tar options after packlist resolves.
        // Strip the on-disk manifest selected for packing, even if the
        // caller updated it while enumerating files.
        let mut current = read_manifest(&self.root, false)?;
        let strip = current
            .content
            .as_object_mut()
            .and_then(|o| o.shift_remove("patchedDependencies"))
            .is_some();
        let tar_options = Self::tar_create_options(&self.root);
        let mut tar = Builder::new(GzEncoder::new(
            Vec::new(),
            Compression::new(tar_options.gzip_level),
        ));
        let mut total = 0u64;
        for path in files {
            if path.contains(['\\', ':'])
                || path.split('/').any(|part| matches!(part, "" | "." | ".."))
            {
                return Err(Error::new(ErrorKind::InvalidInput, "invalid packlist path"));
            }
            let source = self.root.join(&path);
            let meta = source.symlink_metadata()?;
            if !meta.is_file() || !source.canonicalize()?.starts_with(&self.root) {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "invalid packlist source",
                ));
            }
            let rewritten = if path == "package.json" && strip {
                Some(current.render_for_pack().map_err(Error::other)?)
            } else {
                None
            };
            let size = rewritten.as_ref().map_or(meta.len(), |s| s.len() as u64);
            total = total
                .checked_add(size.max(meta.len()))
                .filter(|n| *n <= 1024 * 1024 * 1024)
                .ok_or_else(|| Error::other("unpacked size limit exceeded"))?;
            #[cfg(unix)]
            let mut mode = portable_file_mode(&meta);
            #[cfg(not(unix))]
            let mut mode = 0o644;
            let entry = format!("{}{path}", tar_options.prefix);
            if !tar_options.filter(&self.package, &entry, &mut mode) {
                continue;
            }
            let mut header = Header::new_ustar();
            header.set_mode(mode);
            header.set_mtime(tar_options.mtime);
            header.set_size(size);
            if let Some(text) = rewritten {
                tar.append_data(&mut header, entry, text.as_bytes())?;
            } else {
                append_source(&mut tar, &mut header, &entry, fs::File::open(source)?)?;
            }
        }
        let bytes = tar.into_inner()?.finish()?;
        if let Some(sri) = opts.integrity {
            Integrity::parse(sri)?.check_data(&bytes)?;
        }
        Ok(bytes)
    }
    pub fn extract(&self, dest: &Path) -> io::Result<Value> {
        let bytes = self.tarball()?;
        let mode = super::ArchiveMode::extraction(self.allow_git_ignore);
        super::extract_with_mode(&bytes, dest, mode)?;
        Ok(json!({
            "resolved":self.package["_resolved"],
            "integrity":self.integrity.borrow().as_str(),
            "from":self.package["_from"]
        }))
    }
}

// npm/cli 7acc3775 node-tar write-entry.js checks for early and late
// EOF. Use a fixed stream to simulate changes between stat and read.
#[test]
fn packed_source_must_match_its_header() {
    let pack = |bytes: &[u8]| {
        let mut tar = Builder::new(Vec::new());
        let mut header = Header::new_ustar();
        header.set_size(3);
        append_source(&mut tar, &mut header, "package/sample", bytes)
    };
    pack(b"abc").unwrap();
    assert_eq!(pack(b"ab").unwrap_err().kind(), ErrorKind::UnexpectedEof);
    let err = pack(b"abcd").unwrap_err();
    assert_eq!(err.to_string(), "did not encounter expected EOF");
}
