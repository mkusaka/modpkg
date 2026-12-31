//! Read an already packed archive in tar order. Packlist rules only apply
//! while creating a tarball from a directory, never to published contents.
use crate::untar::{File, Source};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read},
    path::Path,
};

const LIMIT: u64 = 1024 * 1024 * 1024;

type Archive = (Source, serde_json::Value);

pub(super) fn read(path: &Path, include: impl Fn(&str) -> bool) -> Result<Source, String> {
    let file = fs::File::open(path).map_err(diagnostic)?;
    let (source, pkg) = read_parts(BufReader::new(file), include).map_err(diagnostic)?;
    // FileFetcher reads the extracted manifest even for --diff-name-only.
    // This check must not rewrite the archived bytes or probe local bin paths.
    if !modpkg_package_json::has_content(&pkg) {
        return Err(modpkg_package_json::NO_CONTENT.into());
    }
    modpkg_package_json::PackageJson::validate_bin_declarations(&pkg)
        .map_err(crate::untar::bin_error)?;
    Ok(source)
}

pub(super) fn read_from(file: impl BufRead, include: impl Fn(&str) -> bool) -> io::Result<Source> {
    // Registry manifests were normalized separately during version selection.
    read_parts(file, include).map(|(source, _)| source)
}

fn read_parts(mut file: impl BufRead, include: impl Fn(&str) -> bool) -> io::Result<Archive> {
    // node-tar waits for four bytes before selecting its decompressor.
    // Replay a short initial read without buffering the rest of the input.
    let prefix = file.fill_buf()?;
    if prefix.is_empty() {
        return Err(io::Error::other("Cache input stream was empty"));
    }
    if prefix.len() < 4 {
        let mut bytes = [0; 4];
        if let Err(error) = file.read_exact(&mut bytes) {
            return Err(if error.kind() == io::ErrorKind::UnexpectedEof {
                unrecognized()
            } else {
                error
            });
        }
        return read_stream(bytes.as_slice().chain(file), include);
    }
    read_stream(file, include)
}

fn unrecognized() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unrecognized archive")
}

fn read_stream(mut file: impl BufRead, include: impl Fn(&str) -> bool) -> io::Result<Archive> {
    let prefix = file.fill_buf()?;
    if prefix.starts_with(&[0x1f, 0x8b]) {
        unpack(modpkg_pacote::gzip_reader(file)?, include, true)
    } else if prefix.starts_with(&modpkg_pacote::zstd::MAGIC) {
        unpack(modpkg_pacote::zstd::reader(file)?, include, true)
    } else {
        unpack(file, include, false)
    }
}

#[derive(Debug)]
struct ManifestError(String);

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ManifestError {}

pub(super) fn diagnostic(error: io::Error) -> String {
    // libnpmdiff resolves the package manifest before untar.js runs.
    if let Some(json) = error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<ManifestError>())
    {
        return format!("EJSONPARSE: {json}");
    }
    let detail = error.to_string();
    let code = match modpkg_pacote::archive_error_code(&error) {
        "ETAR" if detail == "Cache input stream was empty" => "ENODATA",
        "ETAR" if detail != "unrecognized archive" => "EDIFFUNTAR",
        code => code,
    };
    format!("{code}: {detail}")
}

fn checked_name(path: &str, regular: bool) -> io::Result<(&str, bool)> {
    let (prefix, name) = path
        .split_once('/')
        .ok_or_else(|| io::Error::other("missing package prefix"))?;
    // node-tar recognizes legacy directory markers before considering
    // the recorded size. Keep validating the directory components.
    let directory = regular && path.ends_with('/');
    let member = if directory {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    let root = directory && name.is_empty();
    let invalid = member.split('/').any(|p| matches!(p, "" | "." | ".."));
    if prefix.is_empty()
        || prefix == ".."
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || !root && invalid
    {
        return Err(io::Error::other("invalid tarball path"));
    }
    Ok((name, directory))
}

fn drain(entry: &mut tar::Entry<'_, impl Read>) -> io::Result<()> {
    if io::copy(entry, &mut io::sink())? != entry.size() {
        return Err(io::Error::other("truncated archive entry"));
    }
    Ok(())
}

fn unpack(
    reader: impl Read,
    include: impl Fn(&str) -> bool,
    compressed: bool,
) -> io::Result<Archive> {
    let mut archive = tar::Archive::new(reader.take(LIMIT + 1));
    let mut source = Source::default();
    let mut filtered_manifest = None;
    let mut pending = modpkg_pacote::LegacyTarMetadata::default();
    let mut saw_header = false;
    for item in archive.entries()? {
        let mut entry = match item {
            Err(e) if !saw_header && modpkg_pacote::archive_error_code(&e) == "ETAR" => break,
            entry => entry?,
        };
        saw_header = true;
        let kind = entry.header().entry_type();
        let flag = kind.as_byte();
        let vendor = modpkg_pacote::vendor_tar_flag(flag);
        // parse.js rejects nameless metadata before handling EX. It must
        // neither replace the pending name nor consume it as a vendor
        // entry. Dump directories still accept a pending path.
        let metadata = matches!(flag, b'N' | b'X');
        if (metadata || vendor && flag != b'D')
            && entry.header().as_bytes()[0] == 0
            && entry.path_bytes().is_empty()
        {
            if metadata && entry.size() > 1024 * 1024 {
                return Err(io::Error::other("oversized tar metadata"));
            }
            drain(&mut entry)?;
            continue;
        }
        if metadata {
            if entry.header().as_bytes()[157] != 0 {
                return Err(io::Error::other("invalid metadata link"));
            }
            pending.read_header(&mut entry)?;
            continue;
        }
        if kind.is_pax_global_extensions() {
            continue;
        }
        let link = kind.is_symlink() || kind.is_hard_link();
        let target = entry.header().as_bytes()[157] != 0;
        // node-tar rejects a missing or forbidden linkpath before
        // consuming pending metadata. Still validate physical file names
        // and drain the declared bytes without following a target.
        if link != target && (vendor || matches!(flag, 0 | b'0'..=b'7')) {
            if kind.is_file() || kind.is_contiguous() {
                let raw = entry.path_bytes();
                let path = std::str::from_utf8(&raw).map_err(io::Error::other)?;
                checked_name(path, kind.is_file())?;
            }
            drain(&mut entry)?;
            continue;
        }
        // As in pacote, a vendor record outside node-tar's normalFsTypes
        // consumes pending metadata without applying its name or size.
        // GNU dump directories are in normalFsTypes despite being filtered.
        let override_path = if vendor && flag != b'D' {
            pending = modpkg_pacote::LegacyTarMetadata::default();
            None
        } else {
            pending.take_path(entry.size())?
        };
        if kind.is_dir() || link {
            continue;
        }
        // untar.js selects only File entries. Devices, FIFOs and the
        // vendor records skipped by node-tar carry no file contents for
        // the comparison. Consume their bounded bodies without creating
        // paths. Keep sparse and path-changing metadata separate.
        if matches!(flag, b'3' | b'4' | b'6') || vendor {
            drain(&mut entry)?;
            continue;
        }
        if !kind.is_file() && !kind.is_contiguous() {
            return Err(io::Error::other("unsupported archive entry"));
        }
        let raw = entry.path_bytes();
        let physical = std::str::from_utf8(&raw).map_err(io::Error::other)?;
        let (name, directory) = checked_name(physical, kind.is_file())?;
        if override_path.as_deref() == Some("") {
            drain(&mut entry)?;
            continue;
        }
        let (path, name, directory) = if let Some(path) = override_path.as_deref() {
            let (name, directory) = checked_name(path, kind.is_file())?;
            (path, name, directory)
        } else {
            (physical, name, directory)
        };
        if directory {
            drain(&mut entry)?;
            continue;
        }
        // pacote accepts ContiguousFile for the manifest, but untar.js
        // adds only ordinary File entries to the diff.
        let selected = kind.is_file() && include(path);
        if name != "package.json" && !selected {
            continue;
        }
        if entry.size() > LIMIT {
            return Err(io::Error::other("unpacked size limit exceeded"));
        }
        let name = name.to_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        if data.len() as u64 != entry.size() {
            return Err(io::Error::other("truncated archive entry"));
        }
        if name == "package.json" {
            // FileFetcher reads the final manifest after extraction. Keep
            // a separate copy only when untar.js excludes this member.
            if !selected {
                filtered_manifest = Some(data);
                continue;
            }
            filtered_manifest = None;
        }
        let mode = modpkg_pacote::tar_mode(entry.header())?
            .ok_or_else(|| io::Error::other("invalid tarball mode"))?;
        let mode = format!("100{mode:o}");
        if source
            .refs
            .insert(name.clone(), File { mode, data })
            .is_none()
        {
            source.files.push(name);
        }
    }
    // tar ends at a zero block, so explicitly consume and verify the gzip trailer.
    let mut trailer = archive.into_inner();
    if !saw_header {
        // As in pacote and libnpmpack, check for a nearby gzip failure
        // without draining unbounded rejected input for a diagnostic.
        if compressed {
            io::copy(&mut trailer.take(16 * 1024), &mut io::sink())?;
        }
        return Err(unrecognized());
    }
    io::copy(&mut trailer, &mut io::sink())?;
    if trailer.limit() == 0 {
        return Err(io::Error::other("unpacked size limit exceeded"));
    }
    let data = filtered_manifest
        .as_ref()
        .or_else(|| source.refs.get("package.json").map(|file| &file.data))
        .ok_or_else(|| io::Error::other("missing package.json"))?;
    // Decode like pacote without rewriting the original file for diffing.
    let text = String::from_utf8_lossy(data);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let pkg: serde_json::Value = serde_json::from_str(text).map_err(|error| {
        let message = modpkg_package_json::syntax_error(text.as_bytes(), &error);
        io::Error::other(ManifestError(message))
    })?;
    source.set_manifest(&pkg).map_err(io::Error::other)?;
    Ok((source, pkg))
}
