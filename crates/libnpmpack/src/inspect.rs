//! Read-only getContents for downloaded package archives (npm/cli/lib/utils/tar.js).
use modpkg_pacote::tar_reader;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{self, Error, Read},
};

fn data_file(header: &tar::Header) -> bool {
    let kind = header.entry_type();
    // node-tar's ContiguousFile carries ordinary bytes. Do not treat a
    // malformed header with a link target as a second kind of file.
    kind.is_file() || kind.is_contiguous() && header.as_bytes()[157] == 0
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

// node-tar ReadEntry reports only permission bits and leaves a missing
// mode undefined. An explicit octal zero must still be present in JSON.
fn listed_mode(header: &tar::Header) -> io::Result<Option<u32>> {
    let field = &header.as_bytes()[100..108];
    let mode = if field[..4] == [0x80, 0, 0, 0] {
        // Match pacote's supported positive base-256 range.
        u32::from_be_bytes(field[4..].try_into().unwrap())
    } else {
        let prefix = field.split(|&byte| byte == 0).next().unwrap_or_default();
        if prefix.iter().all(|b| b.is_ascii_whitespace() || *b == 11) {
            return Ok(None);
        }
        header.mode()?
    };
    Ok(Some(mode & 0o7777))
}

pub fn inspect(data: &[u8]) -> io::Result<Value> {
    inspect_manifest(data).map(|(contents, _)| contents)
}

pub fn inspect_manifest(data: &[u8]) -> io::Result<(Value, Value)> {
    let limit = 1024 * 1024 * 1024u64;
    let mut decoder = tar_reader(data)?.take(limit);
    let mut manifest = Value::Null;
    let mut names = HashSet::new();
    let mut files = vec![];
    let mut unpacked = 0;
    for entry in tar::Archive::new(&mut decoder).entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        let path = std::str::from_utf8(&entry.path_bytes())
            .ok()
            .and_then(|s| s.strip_prefix("package/"))
            .ok_or_else(|| Error::other("invalid archive path"))?
            .to_string();
        let component_path = if kind.is_dir() {
            path.strip_suffix('/').unwrap_or(&path)
        } else {
            &path
        };
        let root = kind.is_dir() && path.is_empty();
        let file = data_file(entry.header());
        if !(file || kind.is_dir())
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || (!root
                && component_path
                    .split('/')
                    .any(|s| matches!(s, "" | ".." | ".")))
            || names.len() >= 100_000
            || !names.insert(component_path.to_owned())
        {
            return Err(Error::other("invalid archive entry"));
        }
        if file && path == "package.json" {
            if entry.size() > 16 * 1024 * 1024 {
                return Err(Error::other("package.json exceeds size limit"));
            }
            // npm/libnpmpack reads this through pacote and package-json.
            // Strip one initial UTF-8 BOM without buffering the manifest
            // or changing the size and hashes of the original archive.
            let mut prefix = [0; 3];
            let count = entry.size().min(3) as usize;
            entry.read_exact(&mut prefix[..count])?;
            let bytes = &prefix[..count];
            let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            manifest = serde_json::from_reader(json.chain(&mut entry))?;
        }
        unpacked += entry.size();
        let mut file = json!({"path":path,"size":entry.size()});
        if let Some(mode) = listed_mode(entry.header())? {
            file["mode"] = Value::from(mode);
        }
        files.push(file);
    }
    io::copy(&mut decoder, &mut io::sink())?;
    if decoder.limit() == 0 {
        return Err(Error::other("archive exceeds size limit"));
    }
    let name = manifest["name"]
        .as_str()
        .ok_or_else(|| Error::other("Could not read package.json from tarball"))?;
    let version = manifest["version"].as_str().unwrap_or_default();
    if !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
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
    let bundled = bundled_names(&files);
    crate::order::sort(&mut files);
    let shasum = modpkg_ssri::from_data(data, "sha1")?.hex_digest();
    let integrity = modpkg_ssri::from_data(data, "sha512")?.to_string();
    Ok((
        json!({"name":name,"version":version,"filename":filename,"id":format!("{name}@{version}"),"size":data.len(),"unpackedSize":unpacked,"files":files,"entryCount":files.len(),"bundled":bundled,"shasum":shasum,"integrity":integrity}),
        manifest,
    ))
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
        for entry in tar::Archive::new(decoder).entries()? {
            let mut entry = entry?;
            if entry.path_bytes().as_ref() != wanted.as_bytes() {
                continue;
            }
            if !data_file(entry.header()) || entry.size() > 16 * 1024 * 1024 {
                return Ok(None);
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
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
        packed.data[crc] ^= 1;
        assert!(inspect(&packed.data).is_err());
    }
}

// npm/cli 7acc3775 pacote/lib/fetcher.js accepts /File$/ including
// node-tar's ContiguousFile, also listed by lib/utils/tar.js getContents.
#[test]
fn contiguous_package_files_are_read_as_regular_payloads() {
    for flag in *b"27" {
        assert!(inspect(&sample_archive(flag, true)).is_err());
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
        (*b"0000000\0", Some(0)),
        ([0x80, 0, 0, 0, 0, 0, 1, 0xed], Some(0o755)),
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
