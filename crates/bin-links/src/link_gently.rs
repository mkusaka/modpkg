#[cfg(unix)]
use std::fs;
use std::{
    io,
    path::{Path, PathBuf},
};

fn relative(dir: &Path, src: &Path) -> PathBuf {
    let common = dir
        .components()
        .zip(src.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut result = PathBuf::new();
    for _ in dir.components().skip(common) {
        result.push("..");
    }
    result.extend(src.components().skip(common));
    result
}

#[cfg(unix)]
pub fn link_gently(pkg: &Path, src: &Path, dest: &Path, force: bool) -> io::Result<bool> {
    let target = relative(dest.parent().expect("bin target"), src);
    if let Ok(st) = fs::symlink_metadata(dest) {
        if st.is_symlink() && fs::read_link(dest)? == target {
            return Ok(false);
        }
        if !force
            && !(st.is_symlink()
                && dest
                    .canonicalize()
                    .is_ok_and(|p| pkg.canonicalize().is_ok_and(|root| p.starts_with(root))))
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "EEXIST: file already exists",
            ));
        }
        fs::remove_file(dest)?;
    }
    std::os::unix::fs::symlink(target, dest)?;
    Ok(true)
}

#[cfg(windows)]
pub fn link_gently(_pkg: &Path, src: &Path, dest: &Path, force: bool) -> io::Result<bool> {
    use std::io::Write;
    let target = relative(dest.parent().expect("bin target"), src);
    let target = target
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid shim target"))?;
    if !target
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "@_ .-\\/".contains(c))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported shim target",
        ));
    }
    let files = super::get_paths::shims(dest);
    let scripts = [
        format!(
            "#!/bin/sh\nexec node \"$(dirname \"$0\")/{}\" \"$@\"\n",
            target.replace('\\', "/")
        ),
        format!("@echo off\r\nnode \"%~dp0{target}\" %*\r\n"),
        format!("& node \"$PSScriptRoot\\{target}\" @args\nexit $LASTEXITCODE\n"),
    ];
    if !force && files.iter().any(|f| f.exists()) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "EEXIST: file already exists",
        ));
    }
    for (file, script) in files.iter().zip(scripts) {
        let mut temp = tempfile::NamedTempFile::new_in(file.parent().expect("bin target"))?;
        temp.write_all(script.as_bytes())?;
        temp.persist(file)?;
    }
    Ok(true)
}
