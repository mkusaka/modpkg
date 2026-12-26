//! Read-only getContents for downloaded package archives (npm/cli/lib/utils/tar.js).
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{self, Error, Read},
};

pub fn inspect(data: &[u8]) -> io::Result<Value> {
    inspect_manifest(data).map(|(contents, _)| contents)
}

pub fn inspect_manifest(data: &[u8]) -> io::Result<(Value, Value)> {
    let limit = 1024 * 1024 * 1024u64;
    let mut decoder = GzDecoder::new(data).take(limit);
    let mut manifest = Value::Null;
    let mut names = HashSet::new();
    let mut files = vec![];
    let mut bundled = vec![];
    let mut unpacked = 0;
    for entry in tar::Archive::new(&mut decoder).entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let path = std::str::from_utf8(&entry.path_bytes())
            .ok()
            .and_then(|s| s.strip_prefix("package/"))
            .ok_or_else(|| Error::other("invalid archive path"))?
            .to_string();
        if !kind.is_file()
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|s| matches!(s, "" | ".." | "."))
            || names.len() >= 100_000
            || !names.insert(path.clone())
        {
            return Err(Error::other("invalid archive entry"));
        }
        if path == "package.json" {
            if entry.size() > 16 * 1024 * 1024 {
                return Err(Error::other("package.json exceeds size limit"));
            }
            manifest = serde_json::from_reader(&mut entry)?;
        }
        if let Some(relative) = path.strip_prefix("node_modules/") {
            let mut parts = relative.split('/');
            if let Some(first) = parts.next() {
                let dep = if first.starts_with('@') {
                    format!("{first}/{}", parts.next().unwrap_or_default())
                } else {
                    first.to_owned()
                };
                if !bundled.contains(&dep) {
                    bundled.push(dep)
                }
            }
        }
        unpacked += entry.size();
        files.push(json!({"path":path,"size":entry.size(),"mode":entry.header().mode()?}));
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
    files.sort_by_cached_key(|v| {
        let path = v["path"].as_str().unwrap_or_default();
        (path.starts_with(char::is_lowercase), path.to_lowercase())
    });
    let shasum = modpkg_ssri::from_data(data, "sha1")?.hex_digest();
    let integrity = modpkg_ssri::from_data(data, "sha512")?.to_string();
    Ok((
        json!({"name":name,"version":version,"filename":filename,"id":format!("{name}@{version}"),"size":data.len(),"unpackedSize":unpacked,"files":files,"entryCount":files.len(),"bundled":bundled,"shasum":shasum,"integrity":integrity}),
        manifest,
    ))
}
