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
    install_shims(&super::get_paths::shims(dest), target, force)?;
    Ok(true)
}

#[cfg(any(windows, test))]
fn shim_matches(file: &Path, expected: &str) -> io::Result<Option<bool>> {
    let metadata = match std::fs::symlink_metadata(file) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    Ok(Some(
        metadata.is_file()
            && metadata.len() == expected.len() as u64
            && std::fs::read(file)? == expected.as_bytes(),
    ))
}

#[cfg(any(windows, test))]
fn install_shims(files: &[PathBuf], target: &str, force: bool) -> io::Result<()> {
    use std::io::Write;
    // Check the entire set before repairing a partial installation. Only reuse
    // regular files matching our exact launcher for this package and script.
    let mut pending = Vec::new();
    for (file, script) in files.iter().zip(scripts(target)) {
        if !force {
            match shim_matches(file, &script)? {
                Some(true) => continue,
                Some(false) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "EEXIST: file already exists",
                    ));
                }
                None => (),
            }
        }
        pending.push((file, script));
    }
    for (file, script) in pending {
        let mut temp = tempfile::NamedTempFile::new_in(file.parent().expect("bin target"))?;
        temp.write_all(script.as_bytes())?;
        if force {
            temp.persist(file)?;
        } else {
            temp.persist_noclobber(file)?;
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn scripts(target: &str) -> [String; 3] {
    [
        format!(
            "#!/bin/sh\nexec node \"$(dirname \"$0\")/{}\" \"$@\"\n",
            target.replace('\\', "/")
        ),
        format!("@echo off\r\nnode \"%~dp0{target}\" %*\r\n"),
        format!("& node \"$PSScriptRoot\\{target}\" @args\nexit $LASTEXITCODE\n"),
    ]
}

/// Select only links still pointing at the installed program.
pub fn owned_paths(path: &Path, pkg: &serde_json::Value) -> io::Result<Vec<PathBuf>> {
    let dir = super::bin_target(path, true)?;
    if dir.is_symlink() {
        return Err(io::Error::other("Unexpected bin symlink"));
    }
    let mut paths = vec![];
    for (name, source) in super::bins(pkg) {
        let dest = dir.join(name);
        let target = relative(&dir, &path.join(source));
        #[cfg(unix)]
        if dest.is_symlink() && fs::read_link(&dest)? == target {
            paths.push(dest);
        }
        #[cfg(windows)]
        if let Some(target) = target.to_str() {
            for (file, expected) in super::get_paths::shims(&dest)
                .into_iter()
                .zip(scripts(target))
            {
                if shim_matches(&file, &expected)? == Some(true) {
                    paths.push(file);
                }
            }
        }
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::{install_shims, scripts};
    use std::{fs, io::ErrorKind};

    #[test]
    fn reinstall_windows_shims() {
        let root = tempfile::tempdir().unwrap();
        let files = ["hello", "hello.cmd", "hello.ps1"].map(|name| root.path().join(name));
        let target = r"node_modules\pkg\hello.js";
        install_shims(&files, target, false).unwrap();
        for (file, (path, args)) in files.iter().zip([
            ("node_modules/pkg/hello.js", r#""$@""#),
            (r"%~dp0node_modules\pkg\hello.js", "%*"),
            (r"$PSScriptRoot\node_modules\pkg\hello.js", "@args"),
        ]) {
            let launcher = fs::read_to_string(file).unwrap();
            assert!(launcher.contains(path));
            assert!(launcher.contains(args));
        }
        install_shims(&files, target, false).unwrap();
        for other in [r"node_modules\pk\hello.js", r"node_modules\other\hello.js"] {
            assert_eq!(
                install_shims(&files, other, false).unwrap_err().kind(),
                ErrorKind::AlreadyExists
            );
        }
        fs::remove_file(&files[0]).unwrap();
        fs::write(&files[2], "not a shim").unwrap();
        assert_eq!(
            install_shims(&files, target, false).unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
        assert!(!files[0].exists());
        assert_eq!(fs::read_to_string(&files[2]).unwrap(), "not a shim");
        fs::remove_file(&files[2]).unwrap();
        install_shims(&files, target, false).unwrap();
        for (file, expected) in files.iter().zip(scripts(target)) {
            assert_eq!(fs::read_to_string(file).unwrap(), expected);
        }
        fs::write(&files[0], "not a shim").unwrap();
        install_shims(&files, target, true).unwrap();
        assert_eq!(fs::read_to_string(&files[0]).unwrap(), scripts(target)[0]);
    }

    #[cfg(unix)]
    #[test]
    fn windows_shims_reject_symlinks_even_with_identical_contents() {
        let root = tempfile::tempdir().unwrap();
        let files = ["hello", "hello.cmd", "hello.ps1"].map(|name| root.path().join(name));
        let target = r"node_modules\pkg\hello.js";
        let outside = root.path().join("outside");
        std::os::unix::fs::symlink(&outside, &files[2]).unwrap();
        for dangling in [true, false] {
            if !dangling {
                fs::write(&outside, &scripts(target)[2]).unwrap();
            }
            assert_eq!(
                install_shims(&files, target, false).unwrap_err().kind(),
                ErrorKind::AlreadyExists
            );
            assert!(!files[0].exists());
        }
    }
}
