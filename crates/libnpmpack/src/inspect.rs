//! Read-only getContents for downloaded package archives (npm/cli/lib/utils/tar.js).
use modpkg_pacote::{archive_error_code, tar_mode, tar_reader};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{self, Error, Read},
};

fn data_file(header: &tar::Header) -> bool {
    let kind = header.entry_type();
    // node-tar's ContiguousFile carries ordinary bytes. Do not treat a
    // malformed header with a link target as a second kind of file.
    (kind.is_file() || kind.is_contiguous()) && header.as_bytes()[157] == 0
}

// getContents reports bundled names in archive order, before sorting files.
// An explicit scope directory has no second component, so the optional
// scope in npm's regexp falls back to matching the first component alone.
pub(super) fn bundled_names(files: &[Value]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut bundled = Vec::new();
    for file in files {
        let Some(relative) = file["path"]
            .as_str()
            .and_then(|path| path.strip_prefix("node_modules/"))
        else {
            continue;
        };
        let mut parts = relative.split('/');
        let first = parts.next().unwrap_or_default();
        if first.is_empty() {
            continue;
        }
        let mut name = first;
        if first.starts_with('@')
            && first.len() > 1
            && let Some(second) = parts.next().filter(|part| !part.is_empty())
        {
            name = &relative[..first.len() + 1 + second.len()];
        }
        if seen.insert(name) {
            bundled.push(name.to_owned());
        }
    }
    bundled
}

pub(super) fn listing_entry(path: String, size: u64, mode: Option<u32>) -> Value {
    let mut item = serde_json::Map::with_capacity(3);
    item.insert("path".into(), Value::String(path));
    item.insert("size".into(), size.into());
    if let Some(mode) = mode {
        item.insert("mode".into(), mode.into());
    }
    Value::Object(item)
}

// Collect bundled names before sorting, then move the complete listing
// into the result. Serializing it through json! duplicates every file.
pub(super) fn append_listing(contents: &mut Value, mut files: Vec<Value>) {
    let bundled = bundled_names(&files);
    crate::order::sort(&mut files);
    let count = files.len();
    contents["files"] = Value::Array(files);
    contents["entryCount"] = count.into();
    contents["bundled"] = Value::Array(bundled.into_iter().map(Value::String).collect());
}

// Git archives commonly begin with a global PAX comment. node-tar's
// Pax.encodeBody also writes stat identifiers and a character set label.
// Accept only metadata that cannot change paths, sizes, modes or links.
fn read_stat_metadata<R: Read>(entry: &mut tar::Entry<'_, R>) -> io::Result<()> {
    // The legacy X flag also carries PAX records. Accept only a named,
    // relative metadata header and the same inert fields as global PAX.
    if entry.header().entry_type().as_byte() == b'X' {
        let bytes = entry.path_bytes();
        let path = std::str::from_utf8(&bytes).map_err(Error::other)?;
        if path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(Error::other("invalid old PAX metadata path"));
        }
    }
    if entry.size() > 1024 * 1024 || entry.header().as_bytes()[157] != 0 {
        return Err(Error::other("invalid global tar metadata"));
    }
    let mut body = String::new();
    entry.read_to_string(&mut body)?;
    if body.len() as u64 != entry.size() {
        return Err(Error::other("incomplete global tar metadata"));
    }
    for line in body.split_inclusive('\n') {
        let Some((length, field)) = line.split_once(' ') else {
            return Err(Error::other("invalid global tar metadata"));
        };
        let key = field.split_once('=').map_or("", |(key, _)| key);
        if !line.ends_with('\n')
            || length.parse::<usize>().ok() != Some(line.len())
            || !matches!(
                key,
                "comment"
                    | "mtime"
                    | "atime"
                    | "ctime"
                    | "LIBARCHIVE.creationtime"
                    | "uid"
                    | "gid"
                    | "uname"
                    | "gname"
                    | "charset"
                    | "dev"
                    | "ino"
                    | "nlink"
                    | "SCHILY.dev"
                    | "SCHILY.ino"
                    | "SCHILY.nlink"
            )
        {
            return Err(Error::other("unsupported global tar metadata"));
        }
    }
    Ok(())
}

pub fn inspect(data: &[u8]) -> io::Result<Value> {
    inspect_manifest(data).map(|(contents, _)| contents)
}

const MAX_ENTRIES: usize = 100_000;

pub fn inspect_manifest(data: &[u8]) -> io::Result<(Value, Value)> {
    inspect_with_limit(data, MAX_ENTRIES)
}

fn inspect_with_limit(data: &[u8], max_entries: usize) -> io::Result<(Value, Value)> {
    inspect_archive(data, max_entries, false)
}

// FileFetcher validates a local manifest after unpacking, independently
// of the archive decoder. Keep staging and registry identity checks strict.
#[derive(Debug)]
pub(super) struct LocalManifestError(String);

impl std::fmt::Display for LocalManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LocalManifestError {}

pub(super) fn inspect_local(data: &[u8]) -> io::Result<Value> {
    inspect_archive(data, MAX_ENTRIES, true).map(|(contents, _)| contents)
}

fn validate_local(manifest: &Value) -> Result<(), String> {
    use modpkg_package_json::{NO_CONTENT, PackageJson, has_content};
    if !has_content(manifest) {
        return Err(NO_CONTENT.into());
    }
    PackageJson::validate_bin_declarations(manifest)?;
    if !has_content(&manifest["name"]) || !has_content(&manifest["version"]) {
        return Err("Invalid package, must have name and version".into());
    }
    Ok(())
}

fn inspect_archive(data: &[u8], max_entries: usize, local: bool) -> io::Result<(Value, Value)> {
    let limit = 1024 * 1024 * 1024u64;
    let mut decoder = tar_reader(data)?.take(limit);
    let mut manifest = None;
    let mut names = HashSet::new();
    let mut files = vec![];
    let mut unpacked = 0;
    for (index, entry) in tar::Archive::new(&mut decoder).entries()?.enumerate() {
        // A PAX metadata record is omitted from getContents but still
        // consumes the same inspection budget as an ordinary member.
        if index >= max_entries {
            return Err(Error::other("invalid archive entry"));
        }
        let mut entry = match entry {
            Err(e) if names.is_empty() && archive_error_code(&e) == "ETAR" => break,
            entry => entry?,
        };
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() || kind.as_byte() == b'X' {
            read_stat_metadata(&mut entry)?;
            continue;
        }
        // A type-5 root directory need not end in a slash. It denotes
        // the same member as package/ for duplicate detection, but
        // getContents strips only the literal package/ prefix.
        let dump_dir = kind.as_byte() == b'D' && entry.header().as_bytes()[157] == 0;
        if (kind.is_dir() || dump_dir) && entry.path_bytes().as_ref() == b"package" {
            if entry.size() != 0
                || entry.header().as_bytes()[157] != 0
                || !names.insert(String::new())
            {
                return Err(Error::other("invalid archive entry"));
            }
            let mode = tar_mode(entry.header())?;
            files.push(listing_entry("package".into(), 0, mode));
            continue;
        }
        let path = std::str::from_utf8(&entry.path_bytes())
            .ok()
            .and_then(|s| s.strip_prefix("package/"))
            .ok_or_else(|| Error::other("invalid archive path"))?
            .to_string();
        // Old tar writers used a trailing slash on a file header for
        // directories. Only accept that spelling without a body or link.
        let file = data_file(entry.header());
        let empty_file = file && kind.is_file() && entry.size() == 0;
        let legacy_dir = empty_file && (path.is_empty() || path.ends_with('/'));
        let directory = kind.is_dir() || dump_dir || legacy_dir;
        let component_path = if directory {
            path.strip_suffix('/').unwrap_or(&path)
        } else {
            &path
        };
        let root = directory && path.is_empty();
        if !(file || directory)
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || (!root
                && component_path
                    .split('/')
                    .any(|s| matches!(s, "" | ".." | ".")))
            || !names.insert(component_path.to_owned())
        {
            return Err(Error::other("invalid archive entry"));
        }
        if file && path == "package.json" {
            if entry.size() > 16 * 1024 * 1024 {
                return Err(Error::other("package.json exceeds size limit"));
            }
            // npm/libnpmpack reads this through pacote and package-json.
            // Decode UTF-8 before parsing and remove only the first BOM.
            // Hash and size reporting still use the original archive bytes.
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            if bytes.len() as u64 != entry.size() {
                return Err(Error::other("incomplete package.json"));
            }
            manifest = Some(bytes);
        }
        // node-tar clears Directory sizes but reports GNUDumpDir's
        // incremental directory data. Never interpret that data as files.
        let size = if kind.is_dir() { 0 } else { entry.size() };
        unpacked += size;
        let mode = tar_mode(entry.header())?;
        files.push(listing_entry(path, size, mode));
    }
    // An empty stream or a sequence of zero blocks has no valid member.
    if names.is_empty() {
        // Like pacote's unpack_stream, check for a nearby codec failure
        // before reporting an unrecognized first tar header. Never drain
        // an unbounded amount of rejected input to refine a diagnostic.
        if data.starts_with(&[0x1f, 0x8b]) || data.starts_with(&modpkg_pacote::zstd::MAGIC) {
            io::copy(&mut decoder.take(16 * 1024), &mut io::sink())?;
        }
        return Err(Error::new(
            io::ErrorKind::InvalidData,
            "unrecognized archive",
        ));
    }
    io::copy(&mut decoder, &mut io::sink())?;
    if decoder.limit() == 0 {
        return Err(Error::other("archive exceeds size limit"));
    }
    let missing = || Error::other("Could not read package.json from tarball");
    let bytes = manifest.ok_or_else(missing)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let manifest: Value = serde_json::from_str(text).map_err(|error| {
        if !local {
            return Error::from(error);
        }
        let detail = modpkg_package_json::syntax_error(text.as_bytes(), &error);
        Error::other(LocalManifestError(format!("EJSONPARSE: {detail}")))
    })?;
    if local {
        validate_local(&manifest).map_err(|message| Error::other(LocalManifestError(message)))?;
    }
    let name = manifest["name"].as_str().ok_or_else(missing)?;
    let version = manifest["version"].as_str().unwrap_or_default();
    if modpkg_validate_npm_package_name::validate_legacy(name).is_err()
        || modpkg_node_semver::valid(version).is_none()
        || version.contains(['/', ':', '\\'])
        || version.chars().any(char::is_control)
    {
        return Err(Error::other("invalid staged package name or version"));
    }
    let filename = format!(
        "{}-{version}.tgz",
        name.trim_start_matches('@').replace('/', "-")
    );
    let mut contents = json!({
        "id":format!("{name}@{version}"),"name":name,"version":version,
        "size":data.len(),"unpackedSize":unpacked,
    });
    contents["shasum"] = modpkg_ssri::from_data(data, "sha1")?.hex_digest().into();
    contents["integrity"] = modpkg_ssri::from_data(data, "sha512")?.to_string().into();
    contents["filename"] = filename.into();
    append_listing(&mut contents, files);
    Ok((contents, manifest))
}

impl crate::Archive {
    /// Read a root-level text file from the bytes being published. A postpack
    /// hook may already have replaced or removed the original file.
    pub fn packed_text(&self, name: &str) -> io::Result<Option<String>> {
        if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':']) {
            return Err(Error::other("expected a package root filename"));
        }
        let wanted = format!("package/{name}");
        let decoder = tar_reader(&self.data)?.take(1024 * 1024 * 1024);
        for (index, entry) in tar::Archive::new(decoder).entries()?.enumerate() {
            if index >= MAX_ENTRIES {
                return Err(Error::other("invalid archive entry"));
            }
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            if kind.is_pax_global_extensions() || kind.as_byte() == b'X' {
                read_stat_metadata(&mut entry)?;
                continue;
            }
            if entry.path_bytes().as_ref() != wanted.as_bytes() {
                continue;
            }
            if !data_file(entry.header()) || entry.size() > 16 * 1024 * 1024 {
                return Ok(None);
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            if bytes.len() as u64 != entry.size() {
                return Err(Error::other("incomplete packed text"));
            }
            // Match package-json's fs.readFile(..., 'utf8') for published
            // documentation. Other root-level files retain strict decoding.
            let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
            if name == "AUTHORS" || stem.eq_ignore_ascii_case("README") {
                let text = String::from_utf8(bytes)
                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                return Ok(Some(text));
            }
            return Ok(String::from_utf8(bytes).ok());
        }
        Ok(None)
    }
}

// npm/cli 7acc3775 workspaces/libnpmpack/lib/index.js: pacote.manifest
// uses json-parse-even-better-errors stripBOM before reading a file spec.
#[test]
fn archive_manifest_accepts_one_initial_bom_without_changing_file_sizes() {
    use flate2::{Compression, write::GzEncoder};

    for prefix in ["", "\u{feff}", "\u{feff}\u{feff}", " \u{feff}"] {
        let expected = json!({"name":"sample","version":"1.0.0"});
        let raw = format!("{prefix}{expected}");
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(raw.len() as u64);
        tar.append_data(&mut header, "package/package.json", raw.as_bytes())
            .unwrap();
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let result = inspect_manifest(&bytes);
        if matches!(prefix, "" | "\u{feff}") {
            let (contents, manifest) = result.unwrap();
            assert_eq!(manifest, expected);
            assert_eq!(contents["size"], bytes.len());
            assert_eq!(contents["unpackedSize"], raw.len());
            assert_eq!(contents["files"][0]["size"], raw.len());
        } else {
            assert!(result.is_err());
        }
    }
}

// npm/cli 7acc3775 lib/utils/tar.js getContents counts the root
// directory as an entry and removes only a prefix ending in a slash.
#[test]
fn bare_package_directory_keeps_its_listing_name() {
    fn archive(kind: tar::EntryType, duplicate: bool) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for path in ["package", "package/"] {
            let mut header = tar::Header::new_ustar();
            header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
            header.set_entry_type(kind);
            header.set_mode(0o755);
            header.set_size(0);
            header.set_cksum();
            tar.append(&header, io::empty()).unwrap();
            if !duplicate {
                break;
            }
        }
        let body = br#"{"name":"demo","version":"1.0.0"}"#;
        let mut header = tar::Header::new_ustar();
        header.set_path("package/package.json").unwrap();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, &body[..]).unwrap();
        tar.into_inner().unwrap()
    }
    let data = archive(tar::EntryType::Directory, false);
    let contents = inspect(&data).unwrap();
    assert_eq!(contents["entryCount"], 2);
    assert_eq!(contents["unpackedSize"], 33);
    let files = contents["files"].as_array().unwrap();
    assert!(files.contains(&json!({"path":"package","size":0,"mode":0o755})));
    assert!(inspect(&archive(tar::EntryType::Directory, true)).is_err());
    assert!(inspect(&archive(tar::EntryType::Regular, false)).is_err());
}

// npm/cli 7acc3775 node-tar header.js clears the type-5 size before
// lib/utils/tar.js getContents counts bytes, even for a directory body.
#[test]
fn directory_bodies_do_not_inflate_downloaded_file_sizes() {
    use tar::EntryType::{Directory, Regular};
    let mut tar = tar::Builder::new(Vec::new());
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    for (path, kind, body) in [
        ("package/package.json", Regular, pkg),
        ("package/docs/", Directory, "junk"),
        ("package/docs/a", Regular, "abc"),
        // npm/cli 7acc3775 node-tar read-entry.js emits GNUDumpDir as
        // a listing entry. header.js clears only type 5's physical size.
        ("package/src/", tar::EntryType::new(b'D'), "Ya\0\0"),
    ] {
        let mut header = tar::Header::new_ustar();
        header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(0o755);
        header.set_size(body.len() as u64);
        header.set_cksum();
        tar.append(&header, body.as_bytes()).unwrap();
    }
    let contents = inspect(&tar.into_inner().unwrap()).unwrap();
    assert_eq!(contents["entryCount"], 4);
    assert_eq!(contents["unpackedSize"], pkg.len() + 3 + 4);
    let files = contents["files"].as_array().unwrap();
    assert!(files.contains(&json!({"path":"docs/","size":0,"mode":0o755})));
    assert!(files.contains(&json!({"path":"docs/a","size":3,"mode":0o755})));
    assert!(files.contains(&json!({"path":"src/","size":4,"mode":0o755})));
}

// npm/cli 7acc3775 node-tar header.js and lib/utils/tar.js getContents
// preserve the trailing slash in the listing even for a legacy directory.
#[test]
fn empty_regular_headers_can_represent_directories() {
    fn archive(dir: &str, data: &str) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
        for (path, body) in [
            ("package/", ""),
            ("package/package.json", pkg),
            (dir, data),
            ("package/node_modules/pkg/index.js", "ok"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o755);
            header.set_size(body.len() as u64);
            header.set_cksum();
            tar.append(&header, body.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap()
    }
    let dir = "package/node_modules/pkg/";
    let contents = inspect(&archive(dir, "")).unwrap();
    assert_eq!(contents["entryCount"], 4);
    assert_eq!(contents["bundled"], json!(["pkg"]));
    let files = contents["files"].as_array().unwrap();
    for path in ["", "node_modules/pkg/"] {
        assert!(files.contains(&json!({"path":path,"size":0,"mode":0o755})));
    }
    assert!(inspect(&archive(dir, "x")).is_err());
    assert!(inspect(&archive("package/node_modules/pkg//", "")).is_err());
}

#[cfg(test)]
fn sample_archive(flag: u8, with_target: bool) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    let files = [("package/package.json", pkg), ("package/README", "docs")];
    for (path, body) in files {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::new(flag));
        if with_target {
            header.set_link_name("index.js").unwrap();
        }
        header.set_mode(0o644);
        header.set_size(body.len() as u64);
        tar.append_data(&mut header, path, body.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap()
}

// npm/cli 7acc3775 node-tar parse.js warns TAR_BAD_ARCHIVE for
// truncated bodies. Never publish the readable prefix as documentation.
#[test]
fn packed_text_rejects_incomplete_documentation() {
    for flag in *b"07" {
        let mut data = sample_archive(flag, false);
        // package.json consumes two blocks. Only two of the four bytes
        // promised by the following README header are available.
        data.truncate(3 * 512 + 2);
        let archive = crate::Archive {
            contents: Value::Null,
            manifest: Value::Null,
            data,
        };
        assert!(archive.packed_text("README").is_err());
    }
}

// npm/cli 7acc3775 node-tar parse.js emits GlobalExtendedHeader as
// metadata, leaving it out of lib/utils/tar.js getContents.
#[test]
fn global_pax_comments_are_not_pack_files() {
    fn archive_with(flag: u8, path: &str, body: &str) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::new(flag));
        header.set_mode(0o644);
        header.set_size(body.len() as u64);
        tar.append_data(&mut header, path, body.as_bytes()).unwrap();
        let mut data = tar.into_inner().unwrap();
        data.truncate(1024);
        data.extend(sample_archive(b'0', false));
        data
    }
    let archive = |path: &str, body: &str| archive_with(b'g', path, body);
    let expected = inspect(&sample_archive(b'0', false)).unwrap();
    // libarchive 3.8.1 archive_write_set_format_pax.c stores this
    // timestamp when birth time precedes mtime. node-tar pax.js
    // ignores it, so no file property or extraction path changes.
    let comment = concat!(
        "52 comment=0123456789012345678901234567890123456789\n",
        "48 LIBARCHIVE.creationtime=1672531200.123456789\n",
    );
    // npm/cli 7acc3775 node-tar parse.js EMITMETA also parses
    // OldExtendedHeader without forwarding it to getContents.
    for (flag, path) in [
        (b'g', "pax_global_header"),
        (b'g', "package/README"),
        (b'X', "pax_metadata"),
        (b'X', "package/README"),
    ] {
        let data = archive_with(flag, path, comment);
        assert!(inspect_with_limit(&data, 2).is_err());
        let (contents, manifest) = inspect_with_limit(&data, 3).unwrap();
        assert_eq!(contents["entryCount"], 2);
        assert_eq!(contents["files"], expected["files"]);
        assert_eq!(contents["unpackedSize"], expected["unpackedSize"]);
        let packed = crate::Archive {
            contents,
            manifest,
            data,
        };
        let readme = packed.packed_text("README").unwrap();
        assert_eq!(readme.as_deref(), Some("docs"));
    }
    // npm/cli 7acc3775 node_modules/tar/dist/commonjs/pax.js
    // Pax.encodeBody for a global header with stat metadata.
    let metadata = concat!(
        "17 SCHILY.dev=22\n",
        "17 SCHILY.ino=42\n",
        "18 SCHILY.nlink=1\n",
        "17 charset=UTF-8\n",
        "14 comment=ok\n",
    );
    let contents = inspect(&archive("pax_global_header", metadata)).unwrap();
    assert_eq!(contents["files"], expected["files"]);
    assert_eq!(contents["entryCount"], 2);
    assert_eq!(contents["unpackedSize"], 37);

    for body in [
        "10 size=9\n",
        "12 mode=777\n",
        "99 comment=bad\n",
        "15 path=README\n",
        "19 linkpath=README\n",
        "17 SCHILY.size=9\n",
        "24 LIBARCHIVE.path=evil\n",
        "28 LIBARCHIVE.creationtime=0\n",
    ] {
        assert!(inspect(&archive("pax_global_header", body)).is_err());
        assert!(inspect(&archive_with(b'X', "pax_metadata", body)).is_err());
    }
}

// npm/cli 7acc3775 lib/utils/tar.js getContents returns the same ordered
// report for local packs and downloaded tarballs, visible in --json.
#[test]
fn downloaded_contents_follow_get_contents_property_order() {
    let contents = inspect(&sample_archive(b'0', false)).unwrap();
    let report = contents.as_object().unwrap();
    let keys = report.keys().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            "id",
            "name",
            "version",
            "size",
            "unpackedSize",
            "shasum",
            "integrity",
            "filename",
            "files",
            "entryCount",
            "bundled",
        ]
    );
}

// npm/cli 7acc3775 lib/utils/tar.js getContents and node-tar parse.js:
// gunzip joins members before the tar reader handles file boundaries.
#[test]
fn inspection_and_packed_text_read_all_gzip_members() {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    let plain = sample_archive(b'0', false);
    let uncompressed = inspect(&plain).unwrap();
    assert_eq!(uncompressed["entryCount"], 2);
    assert_eq!(uncompressed["size"], plain.len());
    assert!(inspect(b"not a tarball").is_err());
    for offset in [0, 3, 250, 512, 518, 1000, 1538] {
        let mut data = Vec::new();
        for part in [&plain[..offset], &plain[offset..]] {
            let mut gzip = GzEncoder::new(&mut data, Compression::fast());
            gzip.write_all(part).unwrap();
            gzip.finish().unwrap();
        }
        let crc = data.len() - 8;
        data.extend_from_slice(&[0; 16]);
        let (contents, manifest) = inspect_manifest(&data).unwrap();
        assert_eq!(contents["files"], uncompressed["files"]);
        assert_eq!(contents["entryCount"], 2);
        let mut packed = crate::Archive {
            contents,
            manifest,
            data,
        };
        let readme = packed.packed_text("README").unwrap();
        assert_eq!(readme.as_deref(), Some("docs"));
        for (offset, reason) in [(0, "incorrect data check"), (4, "incorrect length check")] {
            packed.data[crc + offset] ^= 1;
            let err = inspect(&packed.data).unwrap_err();
            assert_eq!(modpkg_pacote::archive_error_code(&err), "Z_DATA_ERROR");
            assert_eq!(err.to_string(), reason);
            packed.data[crc + offset] ^= 1;
        }
        let err = inspect(&packed.data[..crc + 7]).unwrap_err();
        assert_eq!(modpkg_pacote::archive_error_code(&err), "Z_BUF_ERROR");
    }
}

// npm/cli 7acc3775 lib/utils/tar.js delegates compressed input
// detection to node-tar. Split the metadata body across two frames.
#[test]
fn inspection_keeps_zstd_wire_sizes_and_reads_packed_documentation() {
    let plain = sample_archive(b'0', false);
    let expected = inspect(&plain).unwrap();
    let mut data = Vec::new();
    for chunk in [&plain[..520], &plain[520..]] {
        let size = u32::try_from(chunk.len()).unwrap();
        data.extend(modpkg_pacote::zstd::MAGIC);
        data.push(0xa0);
        data.extend(size.to_le_bytes());
        data.extend_from_slice(&((size << 3) | 1).to_le_bytes()[..3]);
        data.extend_from_slice(chunk);
    }
    let (contents, manifest) = inspect_manifest(&data).unwrap();
    assert_eq!(contents["files"], expected["files"]);
    assert_eq!(contents["unpackedSize"], expected["unpackedSize"]);
    assert_eq!(contents["size"], data.len());
    assert_eq!(manifest["name"], "demo");
    assert!(inspect(&data[..data.len() - 1]).is_err());
    // A malformed tar header followed by a truncated Zstandard frame.
    let frame = b"\x28\xb5\x2f\xfd\x60\0\x01\x03\x10\0z";
    let bad = [frame.as_slice(), &modpkg_pacote::zstd::MAGIC].concat();
    let error = inspect(&bad).unwrap_err();
    assert_eq!(archive_error_code(&error), "Z_BUF_ERROR");
    let packed = crate::Archive {
        contents,
        manifest,
        data,
    };
    let readme = packed.packed_text("README").unwrap();
    assert_eq!(readme.as_deref(), Some("docs"));
}

// npm/cli 7acc3775 pacote/lib/fetcher.js accepts /File$/ including
// node-tar's ContiguousFile, also listed by lib/utils/tar.js getContents.
#[test]
fn contiguous_package_files_are_read_as_regular_payloads() {
    // npm/cli 7acc3775 node-tar parse.js rejects a physical linkpath on
    // both File and ContiguousFile, including a purported package.json.
    for flag in *b"0127" {
        let data = sample_archive(flag, true);
        assert!(inspect(&data).is_err());
        let packed = crate::Archive {
            contents: Value::Null,
            manifest: Value::Null,
            data,
        };
        assert!(packed.packed_text("README").unwrap().is_none());
    }
    for flag in *b"07" {
        let data = sample_archive(flag, false);
        let (contents, manifest) = inspect_manifest(&data).unwrap();
        assert_eq!(contents["entryCount"], 2);
        assert_eq!(manifest["name"], "demo");
        let packed = crate::Archive {
            contents,
            manifest,
            data,
        };
        let readme = packed.packed_text("README").unwrap();
        assert_eq!(readme.as_deref(), Some("docs"));
    }
}

// npm/cli 7acc3775 test/lib/utils/tar.js "should getContents of a tarball
// with a node_modules directory included", extended to scoped directories.
#[test]
fn explicit_scope_directories_are_listed_in_first_seen_order() {
    let files = [
        "node_modules/",
        "node_modules/@scope/",
        "node_modules/@scope/pkg/a",
        "node_modules/plain/b",
        "node_modules/@scope/pkg/b",
        "node_modules/@/x",
        "node_modules/@single",
    ]
    .map(|path| json!({"path":path}));
    let expected = ["@scope", "@scope/pkg", "plain", "@", "@single"];
    assert_eq!(bundled_names(&files), expected);
    let mut contents = json!({});
    let files = Vec::from(files);
    let storage = files.as_ptr();
    append_listing(&mut contents, files);
    assert_eq!(contents["entryCount"], 7);
    assert_eq!(contents["bundled"], json!(expected));
    assert_eq!(contents["files"].as_array().unwrap().as_ptr(), storage);
}

// npm/cli 7acc3775 lib/utils/tar.js getContents emits mode zero
// explicitly and JSON omits an undefined mode, while preserving the path.
#[test]
fn listing_entries_reuse_the_path_and_keep_optional_modes() {
    for mode in [None, Some(0), Some(0o755)] {
        let path = String::from("bin/cli.js");
        let storage = path.as_ptr();
        let file = listing_entry(path, 42, mode);
        assert_eq!(file["path"].as_str().unwrap().as_ptr(), storage);
        assert_eq!(file["size"], 42);
        assert_eq!(file.get("mode").cloned(), mode.map(Value::from));
    }
}

// npm/cli 7acc3775 lib/utils/tar.js getContents uses node-tar's
// read-entry.js mode. This affects the listing only, never extraction.
#[test]
fn reported_modes_omit_file_type_bits_and_preserve_special_bits() {
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    for mode in [0, 0o644, 0o4755, 0o7755, 0o100644, 0o104755] {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_mode(mode);
        header.set_size(pkg.len() as u64);
        tar.append_data(&mut header, "package/package.json", pkg.as_bytes())
            .unwrap();
        let data = tar.into_inner().unwrap();
        let contents = inspect(&data).unwrap();
        assert_eq!(contents["files"][0]["mode"], mode & 0o7777);
    }
}

// npm/cli 7acc3775 lib/utils/tar.js getContents, node-tar header.js
// decNumber and read-entry.js. Missing and explicit zero are distinct.
#[test]
fn listings_distinguish_blank_zero_and_binary_modes() {
    for (field, expected) in [
        ([0; 8], None),
        ([b' '; 8], None),
        (*b"88888888", None),
        (*b"abcdefgh", None),
        (*b"0000000\0", Some(0)),
        ([0x80, 0, 0, 0, 0, 0, 1, 0xed], Some(0o755)),
        ([0x80, 0, 0, 1, 0, 0, 1, 0xed], Some(0o755)),
        ([0x80, 0x1f, 0, 0, 0, 0, 0xf, 0xff], Some(0o7777)),
    ] {
        let mut tar = tar::Builder::new(Vec::new());
        let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
        let mut header = tar::Header::new_ustar();
        header.as_mut_bytes()[100..108].copy_from_slice(&field);
        header.set_size(pkg.len() as u64);
        tar.append_data(&mut header, "package/package.json", pkg.as_bytes())
            .unwrap();
        let contents = inspect(&tar.into_inner().unwrap()).unwrap();
        let mode = contents["files"][0].get("mode").cloned();
        assert_eq!(mode, expected.map(Value::from));
    }
}

// npm/cli 7acc3775 workspaces/libnpmpack/lib/index.js calls
// pacote.manifest, which reads package.json as UTF-8 before JSON.parse.
#[test]
fn invalid_utf8_in_a_description_does_not_change_the_archive() {
    let raw = b"{\"name\":\"demo\",\"version\":\"1.0.0\",\"description\":\"oops\xff\"}";
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_ustar();
    header.set_mode(0o644);
    header.set_size(raw.len() as u64);
    tar.append_data(&mut header, "package/package.json", &raw[..])
        .unwrap();
    let data = tar.into_inner().unwrap();
    let (contents, manifest) = inspect_manifest(&data).unwrap();
    assert_eq!(manifest["description"], "oops\u{fffd}");
    assert_eq!(contents["unpackedSize"], raw.len());
    assert_eq!(contents["files"][0]["size"], raw.len());
    assert_eq!(contents["size"], data.len());
}

// npm/cli 7acc3775 @npmcli/package-json/lib/normalize.js authors and readme.
#[test]
fn packed_documentation_replaces_invalid_utf8_without_rewriting_files() {
    let mut tar = tar::Builder::new(Vec::new());
    let body = b"a\xffb\xe2\x82";
    for name in ["AUTHORS", "readme.md", "README", "other"] {
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(body.len() as u64);
        tar.append_data(&mut header, format!("package/{name}"), &body[..])
            .unwrap();
    }
    let packed = crate::Archive {
        contents: Value::Null,
        manifest: Value::Null,
        data: tar.into_inner().unwrap(),
    };
    for name in ["AUTHORS", "readme.md", "README"] {
        let text = packed.packed_text(name).unwrap().unwrap();
        assert_eq!(text, "a\u{fffd}b\u{fffd}");
    }
    assert!(packed.packed_text("other").unwrap().is_none());
    assert_eq!(&packed.data[512..512 + body.len()], body);
}

// npm/cli 7acc3775 npm-package-arg/lib/npa.js setName uses validForOldPackages.
#[test]
fn archive_names_accept_legacy_warnings_but_reject_validation_errors() {
    for (name, valid) in [("FS", true), ("@Org/MyPkg", true), ("bad name", false)] {
        let mut tar = tar::Builder::new(Vec::new());
        let raw = json!({"name":name,"version":"1.0.0"}).to_string();
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(raw.len() as u64);
        tar.append_data(&mut header, "package/package.json", raw.as_bytes())
            .unwrap();
        let result = inspect(&tar.into_inner().unwrap());
        assert_eq!(result.is_ok(), valid, "{name}");
        if valid {
            assert_eq!(result.unwrap()["name"], name);
        }
    }
}

// npm/cli 7acc3775 pack and pacote.manifest: minizlib trailer failures
// take priority over TAR_BAD_ARCHIVE for a small invalid first header.
#[test]
fn bad_first_header_does_not_hide_gzip_diagnostics() {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    for size in [0, 511, 512, 1024] {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(&vec![0; size]).unwrap();
        let empty = gzip.finish().unwrap();
        let error = inspect(&empty).unwrap_err();
        assert_eq!(error.to_string(), "unrecognized archive");
    }
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    gzip.write_all(&b"not a tarball".repeat(60)).unwrap();
    let mut data = gzip.finish().unwrap();
    let err = inspect(&data).unwrap_err();
    assert_eq!(err.to_string(), "unrecognized archive");
    let end = data.len();
    for (offset, reason) in [(8, "incorrect data check"), (4, "incorrect length check")] {
        data[end - offset] ^= 1;
        let err = inspect(&data).unwrap_err();
        assert_eq!(modpkg_pacote::archive_error_code(&err), "Z_DATA_ERROR");
        assert_eq!(err.to_string(), reason);
        data[end - offset] ^= 1;
    }
    let err = inspect(&data[..end - 1]).unwrap_err();
    assert_eq!(modpkg_pacote::archive_error_code(&err), "Z_BUF_ERROR");
}
