//! In-project tarballs, adapted from pacote/lib/file.js.
mod checksum;
pub use checksum::{ChecksumError, FileFetchError};
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_package_json::PackageJson;
use modpkg_ssri::{Integrity, from_data};
use serde_json::Value;
use std::{
    fs,
    io::{self, Error, ErrorKind},
    path::{Component, Path, PathBuf},
};

pub(super) fn save_tarball(dir: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    let builder = {
        // fs-minipass WriteStream defaults to 0666 subject to the
        // caller's umask. Apply it at creation, never by chmod.
        use std::os::unix::fs::PermissionsExt;
        let mut builder = tempfile::Builder::new();
        builder.permissions(fs::Permissions::from_mode(0o666));
        builder
    };
    #[cfg(not(unix))]
    let builder = tempfile::Builder::new();
    let mut temp = builder.tempfile_in(dir)?;
    temp.write_all(bytes)?;
    temp.flush()?;
    temp.persist_noclobber(target)?;
    Ok(())
}

/// The native extractor handles plain, gzip and Zstandard tar archives.
/// Callers still validate the file path, source and integrity separately.
pub fn archive_suffix(input: &str) -> bool {
    [".tgz", ".tar.gz", ".tar"].iter().any(|suffix| {
        input
            .get(input.len().saturating_sub(suffix.len())..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
    })
}

// npm-package-arg fromFile treats one to three URL slashes before
// "./" as a relative file spec. Keep the dot and validate every component
// below, including parents, symlinks and the canonical project boundary.
fn local_input(raw: &str) -> &str {
    let Some(input) = raw.strip_prefix("file:") else {
        return raw;
    };
    let relative = input.trim_start_matches('/');
    if input.len() - relative.len() <= 3 && relative.starts_with("./") {
        relative
    } else {
        input
    }
}

fn local_path(root: &Path, raw: &str) -> io::Result<(PathBuf, String)> {
    let invalid = || {
        Error::new(
            ErrorKind::InvalidInput,
            "EINVALIDFILE: expected a regular in-project .tgz, .tar.gz or .tar file",
        )
    };
    let input = local_input(raw);
    if !archive_suffix(input) || input.contains(':') || cfg!(unix) && input.contains('\\') {
        return Err(invalid());
    }
    let root = root.canonicalize()?;
    let mut path = root.clone();
    for component in Path::new(input).components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) if name != "~" => path.push(name),
            _ => return Err(invalid()),
        }
    }
    for path in path.ancestors().take_while(|p| *p != root) {
        if path.symlink_metadata()?.is_symlink() {
            return Err(invalid());
        }
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(&root) {
        return Err(invalid());
    }
    let metadata = canonical.metadata()?;
    if metadata.is_dir() {
        return Err(Error::new(
            ErrorKind::IsADirectory,
            "EISDIR: illegal operation on a directory, read",
        ));
    }
    if !metadata.is_file() {
        return Err(invalid());
    }
    let relative = path
        .strip_prefix(&root)
        .map_err(|_| invalid())?
        .to_str()
        .ok_or_else(invalid)?
        .replace('\\', "/");
    Ok((canonical, format!("file:{relative}")))
}

/// Read locked bytes and verify them before extraction.
pub fn tarball(root: &Path, raw: &str, sri: &str) -> io::Result<Vec<u8>> {
    let key = Integrity::parse(sri)?;
    let (path, _) = local_path(root, raw)?;
    let bytes = fs::read(path)?;
    key.check_data(&bytes)?;
    Ok(bytes)
}

enum Request<'a> {
    Manifest,
    Dependency(Option<&'a str>),
    Global,
}

// npm reports the requested archive, never a scratch extraction path.
// Keep invalid inputs and errors inside the archive on their own paths.
fn file_diagnostic(root: &Path, raw: &str, error: io::Error) -> String {
    let message = match error.kind() {
        ErrorKind::NotFound => "ENOENT: no such file or directory",
        ErrorKind::NotADirectory => "ENOTDIR: not a directory",
        _ => return error.to_string(),
    };
    match std::path::absolute(root.join(local_input(raw))) {
        Ok(file) => format!("{message}, open '{}'", file.display()),
        Err(_) => error.to_string(),
    }
}

fn read_manifest(root: &Path, raw: &str, request: Request<'_>) -> Result<Value, String> {
    let file_error = |error| file_diagnostic(root, raw, error);
    let (path, resolved) = local_path(root, raw).map_err(file_error)?;
    let bytes = fs::read(path).map_err(file_error)?;
    local_manifest(root, &bytes, &resolved, request)
}

/// Read the manifest through the same extractor used at reification, including
/// entry validation and unpacked-size checks. Never trust embedded lock fields.
pub fn manifest(root: &Path, raw: &str) -> Result<Value, String> {
    read_manifest(root, raw, Request::Manifest)
}

/// A named local dependency can supply the lookup name for an otherwise
/// unnamed package. Do not synthesize a name in the returned manifest.
pub fn dependency_manifest(root: &Path, raw: &str, name: Option<&str>) -> Result<Value, String> {
    read_manifest(root, raw, Request::Dependency(name))
}

pub(crate) fn manifest_from_bytes(
    root: &Path,
    bytes: &[u8],
    resolved: &str,
) -> Result<Value, String> {
    local_manifest(root, bytes, resolved, Request::Manifest)
}

/// Global installs have no project lockfile. npm permits an explicitly
/// selected archive containing an unversioned bundled package there.
pub fn global_manifest(root: &Path, raw: &str) -> Result<Value, String> {
    read_manifest(root, raw, Request::Global)
}

fn local_manifest(
    root: &Path,
    bytes: &[u8],
    resolved: &str,
    request: Request<'_>,
) -> Result<Value, String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    super::extract(bytes, temp.path())
        .map_err(|e| format!("{}: {e}", super::archive_error_code(&e)))?;
    let mut manifest = PackageJson::load_for_normalize(temp.path())?;
    manifest.normalize()?;
    let mut pkg = manifest.content;
    let dependency = match request {
        Request::Dependency(name) => name,
        _ => None,
    };
    let name = pkg
        .get("name")
        .map_or(dependency, Value::as_str)
        .ok_or("missing tarball package name")?;
    let bundled = pkg["bundleDependencies"]
        .as_array()
        .is_some_and(|deps| !deps.is_empty());
    if matches!(request, Request::Dependency(_)) && !bundled && pkg.get("version").is_none() {
        // A direct file dependency is pinned by path and integrity. Validate
        // its name even though there is no published version to parse.
        resolve(Some(name), "*", root).map_err(|e| e.to_string())?;
    } else if !(matches!(request, Request::Global) && bundled && pkg.get("version").is_none()) {
        let version = pkg["version"]
            .as_str()
            .ok_or("missing tarball package version")?;
        if resolve(Some(name), version, root)
            .map_err(|e| e.to_string())?
            .kind
            != Kind::Version
        {
            return Err("EINVALIDVERSION: invalid tarball package version".into());
        }
    }
    let map = pkg.as_object_mut().ok_or("invalid package manifest")?;
    for key in [
        "link",
        "inBundle",
        "dev",
        "devOptional",
        "optional",
        "peer",
        "extraneous",
    ] {
        map.shift_remove(key);
    }
    pkg["resolved"] = resolved.into();
    pkg["integrity"] = from_data(bytes, "sha512")
        .map_err(|e| e.to_string())?
        .to_string()
        .into();
    Ok(pkg)
}

/// FileFetcher.extract applies executable bits to local tarball bins even
/// when the caller disabled bin linking. Never chmod a preexisting file.
pub fn extract(data: &[u8], dest: &Path) -> io::Result<()> {
    extract_with_conflicts(data, dest).map(drop)
}

/// Apply local bin permissions before returning relative archive diagnostics.
pub fn extract_with_conflicts(data: &[u8], dest: &Path) -> io::Result<Vec<super::ArchiveConflict>> {
    let contents = super::extract_with_mode(data, dest, super::ArchiveMode::Extract)?;
    // npm/pacote lib/file.js reads the unpacked manifest on every platform.
    // Only the executable permission adjustment is Unix-specific.
    let files = contents.files;
    if !files.contains(Path::new("package.json")) {
        return Err(Error::new(ErrorKind::InvalidData, "missing package.json"));
    }
    let mut pkg = PackageJson::load_for_normalize(dest).map_err(Error::other)?;
    pkg.normalize().map_err(Error::other)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(bins) = pkg.content["bin"].as_object() {
            for relative in bins.values().filter_map(Value::as_str) {
                let path = Path::new(relative);
                if !files.contains(path) {
                    continue;
                }
                let Ok(file) = fs::File::open(dest.join(path)) else {
                    continue;
                };
                if let Ok(meta) = file.metadata() {
                    let mode = meta.permissions().mode() & 0o777;
                    if mode & 0o111 != 0o111 {
                        let _ = file.set_permissions(fs::Permissions::from_mode(mode | 0o111));
                    }
                }
            }
        }
    }
    Ok(contents.conflicts)
}

/// A file: fetcher retains the validated archive bytes and manifest together.
/// All metadata and subsequent extractions refer to that same content.
pub struct FileFetcher {
    data: Vec<u8>,
    integrity: Integrity,
    package: Value,
    registry: String,
    replace_registry_host: String,
    allow_git_ignore: bool,
}

#[derive(Default)]
pub struct FileOptions<'a> {
    pub full_read_json: bool,
    pub integrity: Option<&'a str>,
    pub registry: Option<&'a str>,
    pub replace_registry_host: Option<&'a str>,
    pub default_integrity_algorithm: Option<&'a str>,
}

/// Archive operations observed during one local open. A cache hit always
/// denotes verified bytes. Invalid cache entries are never sent to tar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileEvent {
    CacheHit,
    CorruptCache,
    ReadSource,
    InvalidPin,
    ChecksumMismatch,
}

impl FileFetcher {
    pub const TYPES: [&'static str; 1] = ["file"];

    pub fn open(
        root: &Path,
        raw: &str,
        cache: &Path,
        full_read_json: bool,
    ) -> Result<Self, String> {
        Self::open_with_options(
            root,
            raw,
            cache,
            &FileOptions {
                full_read_json,
                ..Default::default()
            },
        )
    }

    pub fn open_with_options(
        root: &Path,
        raw: &str,
        cache: &Path,
        options: &FileOptions<'_>,
    ) -> Result<Self, String> {
        Self::open_observed(root, raw, cache, options, |_, _| {})
    }

    /// The observer receives the validated project-relative file spec.
    /// No user callback runs while holding an in-flight download lock.
    pub fn open_observed(
        root: &Path,
        raw: &str,
        cache: &Path,
        options: &FileOptions<'_>,
        mut observe: impl FnMut(&str, FileEvent),
    ) -> Result<Self, String> {
        let cache = crate::fetcher::cache_path(cache);
        Self::open_with_reader(root, raw, &cache, options, None, &mut observe, |path| {
            fs::read(path)
        })
    }

    /// Open with npm-compatible checksum details on failure. For incomplete
    /// digests this reads only the authorized local archive for diagnostics.
    pub fn open_checked(
        root: &Path,
        raw: &str,
        cache: &Path,
        options: &FileOptions<'_>,
    ) -> Result<Self, FileFetchError> {
        let cache = crate::fetcher::cache_path(cache);
        let mut checksum = None;
        Self::open_with_reader(
            root,
            raw,
            &cache,
            options,
            Some(&mut checksum),
            &mut |_, _| {},
            |path| fs::read(path),
        )
        .map_err(|message| FileFetchError { message, checksum })
    }

    fn open_with_reader(
        root: &Path,
        raw: &str,
        cache: &Path,
        options: &FileOptions<'_>,
        report: Option<&mut Option<Box<ChecksumError>>>,
        observe: &mut dyn FnMut(&str, FileEvent),
        read: impl FnOnce(&Path) -> io::Result<Vec<u8>>,
    ) -> Result<Self, String> {
        let (path, from) = local_path(root, raw).map_err(|e| file_diagnostic(root, raw, e))?;
        // An archive can disappear between validation and a cache miss.
        // Format only errors from the source, not a failed cache operation.
        let read_source = || {
            read(&path).map_err(|error| match error.kind() {
                ErrorKind::NotFound | ErrorKind::NotADirectory => {
                    Error::new(error.kind(), file_diagnostic(root, raw, error))
                }
                _ => error,
            })
        };
        let (data, integrity) = if let Some(sri) = options.integrity {
            // Keep the original path validation even on a verified cache hit.
            let pin = match Integrity::parse(sri) {
                Ok(pin) => pin,
                Err(error) => {
                    observe(&from, FileEvent::InvalidPin);
                    if let Some(output) = report
                        && let Ok(data) = read_source()
                    {
                        *output = ChecksumError::describe(sri, &data).map(Box::new);
                    }
                    return Err(error.to_string());
                }
            };
            let mut reason = None;
            let mut mismatch = false;
            let data = super::cached_by_digest(
                pin,
                cache,
                false,
                true,
                |kind| {
                    reason = Some(kind);
                    read_source()
                },
                |bytes| {
                    mismatch = true;
                    if let Some(output) = report {
                        *output = ChecksumError::describe(sri, bytes).map(Box::new);
                    }
                },
            );
            if let Some(reason) = reason {
                if reason == ErrorKind::InvalidData {
                    observe(&from, FileEvent::CorruptCache);
                }
                observe(&from, FileEvent::ReadSource);
                if mismatch {
                    observe(&from, FileEvent::ChecksumMismatch);
                }
            } else if data.is_ok() {
                observe(&from, FileEvent::CacheHit);
            }
            data.map_err(|e| e.to_string())?
        } else {
            observe(&from, FileEvent::ReadSource);
            let data = read_source().map_err(|e| e.to_string())?;
            let algorithm = options
                .default_integrity_algorithm
                .filter(|name| !name.is_empty())
                .unwrap_or("sha512");
            let digest = from_data(&data, algorithm).map_err(|e| e.to_string())?;
            (
                data,
                Integrity::parse(&digest.to_string()).map_err(|e| e.to_string())?,
            )
        };
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        // This private extraction only loads the manifest. Keep parsing
        // outside the tar error mapping, and defer executable modes to
        // the actual destination where the normalized bins are known.
        let mode = super::ArchiveMode::Extract;
        let contents = super::extract_with_mode(&data, temp.path(), mode)
            .map_err(|e| format!("{}: {e}", super::archive_error_code(&e)))?;
        if !contents.files.contains(Path::new("package.json")) {
            return Err("ETAR: missing package.json".into());
        }
        drop(contents);
        let mut package = if options.full_read_json {
            PackageJson::prepare(temp.path())?.content
        } else {
            let mut json = PackageJson::load_for_normalize(temp.path())?;
            json.normalize()?;
            json.content
        };
        if options.integrity.is_none() {
            modpkg_cacache::write(cache, &integrity, &data).map_err(|e| e.to_string())?;
        }
        package["_integrity"] = integrity.to_string().into();
        package["_resolved"] = path.to_str().ok_or("invalid tarball path")?.into();
        package["_from"] = from.into();
        let registry = options
            .registry
            .filter(|value| !value.is_empty())
            .unwrap_or("https://registry.npmjs.org")
            .trim_end_matches('/')
            .to_string();
        let replace_registry_host = match options.replace_registry_host {
            None | Some("" | "npmjs") => "registry.npmjs.org",
            Some(mode) => mode,
        }
        .into();
        Ok(Self {
            data,
            integrity,
            package,
            registry,
            replace_registry_host,
            allow_git_ignore: false,
        })
    }

    /// Canonical local path validated when the archive was opened.
    pub fn resolve(&self) -> &str {
        self.package["_resolved"]
            .as_str()
            .expect("validated tarball path")
    }

    pub fn integrity(&self) -> &Integrity {
        &self.integrity
    }

    /// Only add verified digests. Clearing the option does not discard a
    /// previously checked lock pin.
    pub fn set_integrity(&mut self, sri: Option<&str>) -> io::Result<()> {
        if let Some(sri) = sri {
            let extra = Integrity::parse(sri)?;
            extra.check_data(&self.data)?;
            self.integrity.merge(&extra)?;
            self.package["_integrity"] = self.integrity.to_string().into();
        }
        Ok(())
    }
    pub fn registry(&self) -> &str {
        &self.registry
    }

    pub fn replace_registry_host(&self) -> &str {
        &self.replace_registry_host
    }

    pub fn tarball(&self) -> &[u8] {
        &self.data
    }

    /// Write the exact archive backing this manifest. Publish only after a
    /// complete write and never replace a pre-existing destination.
    pub fn tarball_file(&self, target: &Path) -> io::Result<()> {
        let dir = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        save_tarball(dir, target, &self.data)
    }

    /// Return pacote's source metadata only after the copy has been published.
    pub fn tarball_file_with_info(&self, target: &Path) -> io::Result<Value> {
        self.tarball_file(target)?;
        Ok(serde_json::json!({
            "integrity":self.package["_integrity"],
            "resolved":self.package["_resolved"],
            "from":self.package["_from"]
        }))
    }

    pub fn write_tarball(&self, mut output: impl io::Write) -> io::Result<()> {
        output.write_all(&self.data)?;
        output.flush()
    }

    pub fn manifest(&self) -> &Value {
        &self.package
    }

    pub fn packument(&self, tag: &str) -> Result<Value, String> {
        packument(&self.package, tag)
    }

    /// Preserve .gitignore alongside .npmignore during extraction.
    pub fn with_git_ignore(mut self, allow: bool) -> Self {
        self.allow_git_ignore = allow;
        self
    }

    pub fn extract(&self, dest: &Path) -> io::Result<Value> {
        // open_checked already read the manifest from these verified bytes.
        // Match bin names before renaming ignore files, as in lib/file.js.
        let mode = super::ArchiveMode::with_manifest(self.allow_git_ignore, &self.package);
        super::extract_with_mode(&self.data, dest, mode)?;
        Ok(serde_json::json!({
            "resolved":self.package["_resolved"],
            "integrity":self.package["_integrity"],
            "from":self.package["_from"]
        }))
    }
}

pub(crate) fn packument(package: &Value, tag: &str) -> Result<Value, String> {
    packument_with_integrity(package, tag, &package["_integrity"])
}

pub(crate) fn packument_with_integrity(
    package: &Value,
    tag: &str,
    integrity: &Value,
) -> Result<Value, String> {
    // pacote/lib/fetcher.js defaults an empty defaultTag to latest.
    let tag = if tag.is_empty() { "latest" } else { tag };
    // FileFetcher.packument constructs a computed property even when
    // version is absent. JSON.stringify omits undefined object values.
    let number = modpkg_package_json::PackageJson::version_key(package)?;
    let path = package["_resolved"]
        .as_str()
        .ok_or("invalid tarball path")?;
    let fields = package.as_object().ok_or("invalid package manifest")?;
    let mut version = serde_json::Map::with_capacity(fields.len() + 1);
    // Object spread replaces dist at its original position. Reserve its
    // slot without cloning the old tarball metadata just to discard it.
    for (key, field) in fields {
        let value = if key == "dist" {
            Value::Null
        } else {
            field.clone()
        };
        version.insert(key.clone(), value);
    }
    let dist = serde_json::json!({
        "tarball":format!("file:{path}"), "integrity":integrity
    });
    version.insert("dist".into(), dist);
    let mut result = serde_json::Map::with_capacity(3);
    if let Some(name) = fields.get("name") {
        result.insert("name".into(), name.clone());
    }
    let mut tags = serde_json::Map::with_capacity(1);
    if let Some(value) = fields.get("version") {
        tags.insert(tag.into(), value.clone());
    }
    result.insert("dist-tags".into(), Value::Object(tags));
    // The manifest spread above already owns all nested package data.
    // Move it into versions instead of serializing it a second time.
    let mut versions = serde_json::Map::with_capacity(1);
    versions.insert(number.into_owned(), Value::Object(version));
    result.insert("versions".into(), Value::Object(versions));
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    // npm/pacote v22.0.1 lib/file.js FileFetcher.packument and
    // test/file.js "basic": replace the entire dist of the spread copy.
    #[test]
    fn local_packument_replaces_dist_without_mutating_the_cached_manifest() {
        let package = serde_json::json!({
            "name":"demo", "version":"1.2.3", "_resolved":"demo.tgz", "_integrity":null,
            "dist":{"tarball":"old","extra":true}, "dependencies":{"a":"1"}
        });
        let mut result = packument(&package, "").unwrap();
        assert_eq!(result["dist-tags"]["latest"], "1.2.3");
        let version = &mut result["versions"]["1.2.3"];
        let expected = serde_json::json!({"tarball":"file:demo.tgz","integrity":null});
        assert_eq!(version["dist"], expected);
        assert_eq!(version["dependencies"]["a"], "1");
        version["dependencies"]["a"] = "2".into();
        assert_eq!(package["dependencies"]["a"], "1");
        assert_eq!(package["dist"]["extra"], true);
        assert_eq!(package["dist"]["tarball"], "old");
    }

    // npm/cli 7acc3775 pacote/lib/file.js packument uses object spread
    // and then assigns dist, retaining an existing property's position.
    #[test]
    fn synthetic_distribution_keeps_the_original_property_position() {
        let package = serde_json::json!({
            "name":"demo", "dist":{"files":["stale"]}, "version":"1.0.0", "_resolved":"a"
        });
        let mut absent = package.clone();
        absent.as_object_mut().unwrap().shift_remove("dist");
        for (input, expected) in [
            (package, ["name", "dist", "version", "_resolved"]),
            (absent, ["name", "version", "_resolved", "dist"]),
        ] {
            let result = packument(&input, "next").unwrap();
            let version = &result["versions"]["1.0.0"];
            let fields = version.as_object().unwrap();
            let keys = fields.keys().map(String::as_str).collect::<Vec<_>>();
            assert_eq!(keys, expected);
            assert_eq!(version["dist"]["tarball"], "file:a");
            assert!(version["dist"].get("files").is_none());
        }
    }

    // npm/pacote v22.0.1 lib/file.js uses a computed property for the
    // version map, but an undefined tag value is omitted by JSON.stringify.
    #[test]
    fn omitted_and_null_versions_have_distinct_keys_and_tag_values() {
        let absent = serde_json::json!({"_resolved":"demo.tgz"});
        let null = serde_json::json!({"version":null,"_resolved":"demo.tgz"});
        let a = packument(&absent, "custom").unwrap();
        let b = packument(&null, "custom").unwrap();
        assert!(a.get("name").is_none());
        assert!(a["versions"].get("undefined").is_some());
        assert_eq!(a["dist-tags"], serde_json::json!({}));
        assert!(b["versions"].get("null").is_some());
        assert_eq!(b["dist-tags"], serde_json::json!({"custom":null}));
    }

    #[test]
    fn plain_in_project_tar_manifest_and_extraction() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let data = br#"{"name":"sample","version":"1.0.0"}"#;
        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        archive
            .append_data(&mut header, "package/package.json", &data[..])
            .unwrap();
        let bytes = archive.into_inner().unwrap();
        for name in ["sample.tar", "sample.TAR"] {
            fs::write(root.join(name), &bytes).unwrap();
            let pkg = manifest(root, &format!("file:{name}")).unwrap();
            assert_eq!(pkg["name"], "sample");
            assert_eq!(pkg["version"], "1.0.0");
        }
        let dest = root.join("target");
        fs::create_dir(&dest).unwrap();
        extract(&bytes, &dest).unwrap();
        assert_eq!(fs::read(dest.join("package.json")).unwrap(), &data[..]);
        for name in ["sample.tar.bak", "sample.tar/", "x", "é"] {
            assert!(!archive_suffix(name));
        }
    }

    // npm/pacote v22.0.1 test/fetcher.js "extract" file-not-found
    // can also occur after the initial local path validation.
    #[test]
    fn missing_source_after_cache_lookup_reports_the_requested_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("gone.tgz");
        fs::write(&file, "data").unwrap();
        let pin = from_data(b"data", "sha512").unwrap().to_string();
        for integrity in [None, Some(pin.as_str())] {
            let options = FileOptions {
                integrity,
                ..Default::default()
            };
            let result = FileFetcher::open_with_reader(
                root,
                "file:gone.tgz",
                &root.join("cache"),
                &options,
                None,
                &mut |_, _| {},
                |_| Err(ErrorKind::NotFound.into()),
            );
            let path = std::path::absolute(&file).unwrap();
            let path = path.display();
            let message = format!("ENOENT: no such file or directory, open '{path}'");
            assert_eq!(result.err().unwrap(), message);
        }
    }

    // FileFetcher reads eagerly. Inject the final read failure before
    // exposing either a stream of bytes or its on-disk destination.
    #[test]
    fn fs_read_error() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = root.join("err.tgz");
        let cache = root.join("cache");
        fs::write(
            root.join("abbrev.tgz"),
            include_bytes!("../tests/fixtures/abbrev-1.1.1.tgz"),
        )
        .unwrap();
        for copy in [true, false] {
            let result = FileFetcher::open_with_reader(
                root,
                "file:abbrev.tgz",
                &cache,
                &FileOptions::default(),
                None,
                &mut |_, _| {},
                |path| {
                    fs::read(path)?;
                    Err(Error::other("failed at end of archive"))
                },
            )
            .and_then(|fetcher| {
                if copy {
                    fetcher.tarball_file(&target).map_err(|e| e.to_string())?;
                }
                Ok(fetcher.tarball().to_owned())
            });
            assert_eq!(result.unwrap_err(), "failed at end of archive");
            assert!(!target.exists());
            assert!(!cache.exists());
        }
    }
}
