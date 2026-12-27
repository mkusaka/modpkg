//! Preserve the installed npm distribution's builtin npmrc on global replacement.
//! Only the previous package is a source. Never merge project or user settings.
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

const LIMIT: u64 = 64 * 1024;

fn safe_defaults(raw: &str) -> bool {
    raw.lines().all(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            return true;
        }
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = if key == "prefix" {
            value.trim().strip_prefix("${APPDATA}").unwrap_or(value)
        } else {
            value
        };
        !key.is_empty()
            && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && !["auth", "token", "password", "secret", "cert", "keyfile"]
                .iter()
                .any(|part| key.contains(*part))
            && !value.contains(['@', '$', '\0'])
            && !value.contains("PRIVATE KEY")
    })
}

pub(super) fn preserve(base: &Path, target: &Path, source: &Path) -> io::Result<()> {
    let modules = base.join("node_modules");
    if target != modules.join("npm") {
        return Ok(());
    }
    let parent = source
        .parent()
        .ok_or_else(|| io::Error::other("missing staged package parent"))?;
    for path in [modules.as_path(), target, parent, source] {
        if !path.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("invalid global npm installation path"));
        }
    }
    let builtin = target.join("npmrc");
    let Ok(meta) = builtin.symlink_metadata() else {
        return Ok(());
    };
    if !meta.is_file() {
        return Ok(());
    }
    let mut raw = String::new();
    let Ok(file) = fs::File::open(builtin) else {
        return Ok(());
    };
    if file.take(LIMIT + 1).read_to_string(&mut raw).is_err() {
        return Ok(());
    }
    if raw.len() as u64 > LIMIT || !safe_defaults(&raw) {
        return Err(io::Error::other(
            "cannot safely preserve builtin npmrc, review the existing global npm installation",
        ));
    }
    let destination = source.join("npmrc");
    match destination.symlink_metadata() {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(io::Error::other("invalid staged npmrc path")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    // Replace a staged file, without following a link or truncating an inode
    // possibly shared with another installation.
    let mut temp = tempfile::NamedTempFile::new_in(source)?;
    for line in raw.lines().map(str::trim) {
        if !line.is_empty() && !line.starts_with(['#', ';']) {
            writeln!(temp, "{line}")?;
        }
    }
    temp.persist(destination).map_err(|e| e.error)?;
    Ok(())
}
