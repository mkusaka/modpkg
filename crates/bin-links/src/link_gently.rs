#[cfg(unix)]
use std::fs;
use std::{
    io,
    path::{Path, PathBuf},
};

pub(crate) fn relative(dir: &Path, src: &Path) -> PathBuf {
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
fn link_stat(result: io::Result<fs::Metadata>) -> io::Result<Option<fs::Metadata>> {
    match result {
        Ok(st) => Ok(Some(st)),
        Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(13) => Ok(None), // ENOENT or EACCES, not EPERM
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
pub fn link_gently(pkg: &Path, target: &Path, dest: &Path, force: bool) -> io::Result<bool> {
    let mut replace = force;
    if let Some(st) = link_stat(fs::symlink_metadata(dest))? {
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
        replace = true;
    }
    create_link(target, dest, replace)?;
    Ok(true)
}

#[cfg(unix)]
fn create_link(target: &Path, dest: &Path, replace: bool) -> io::Result<()> {
    use std::os::unix::fs::symlink;
    match symlink(target, dest) {
        Err(e) if replace && e.kind() == io::ErrorKind::AlreadyExists => {
            // Another writer appeared between lstat and symlink. Never
            // recursively remove a directory in the executable path.
            match fs::remove_file(dest) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            symlink(target, dest)
        }
        result => result,
    }
}

#[cfg(windows)]
pub fn link_gently(pkg: &Path, target: &Path, dest: &Path, force: bool) -> io::Result<bool> {
    let target = target
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid shim target"))?;
    let source = dest.parent().expect("bin target").join(target);
    let launchers = node_shim::for_source(pkg, &source, target);
    install_scripts(&super::get_paths::shims(dest), target, force, launchers)?;
    Ok(true)
}

#[cfg(any(windows, test))]
fn shim_matches(file: &Path, expected: [&str; 2]) -> io::Result<Option<bool>> {
    inspect_shim(expected, std::fs::symlink_metadata(file), || {
        std::fs::read(file)
    })
}

#[cfg(any(windows, test))]
fn inspect_shim(
    expected: [&str; 2],
    metadata: io::Result<std::fs::Metadata>,
    read: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<Option<bool>> {
    let result = metadata.and_then(|m| {
        if !m.is_file() || !expected.iter().any(|s| m.len() == s.len() as u64) {
            return Ok(false);
        }
        let bytes = read()?;
        Ok(expected.iter().any(|s| bytes == s.as_bytes()))
    });
    match result {
        Ok(same) => Ok(Some(same)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
fn install_shims(files: &[PathBuf], target: &str, force: bool) -> io::Result<()> {
    install_scripts(files, target, force, scripts(target))
}

#[cfg(any(windows, test))]
fn install_scripts(
    files: &[PathBuf],
    target: &str,
    force: bool,
    launchers: [String; 3],
) -> io::Result<()> {
    use std::io::Write;
    if !target
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "@_ .-\\/".contains(c))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported shim target",
        ));
    }
    // Check the entire set before repairing a partial installation. Only reuse
    // regular files matching our exact launcher for this package and script.
    let mut pending = Vec::new();
    let legacy = (!force).then(|| legacy_scripts(target));
    for (i, (file, script)) in files.iter().zip(launchers).enumerate() {
        if let Some(old) = &legacy {
            match shim_matches(file, [&script, &old[i]])? {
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o755))?;
        }
        if force {
            temp.persist(file)?;
        } else {
            temp.persist_noclobber(file)?;
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
mod node_shim;
#[cfg(test)]
use node_shim::scripts;

// Recognize previously installed mod launchers for the exact same owner.
// New scripts always use the npm templates.
#[cfg(any(windows, test))]
fn legacy_scripts(target: &str) -> [String; 3] {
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
    owned_bins(path, pkg, true)
}

/// Check local .bin owners using the same relative paths and shim templates
/// used at link creation. Callers must first validate the parent directories.
pub fn owned_local_paths(path: &Path, pkg: &serde_json::Value) -> io::Result<Vec<PathBuf>> {
    owned_bins(path, pkg, false)
}

fn owned_bins(path: &Path, pkg: &serde_json::Value, top: bool) -> io::Result<Vec<PathBuf>> {
    let dir = super::bin_target(path, top)?;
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
            let launchers = node_shim::for_source(path, &dir.join(target), target);
            let scripts = launchers.into_iter().zip(legacy_scripts(target));
            for (file, (new, old)) in super::get_paths::shims(&dest).into_iter().zip(scripts) {
                if shim_matches(&file, [&new, &old])? == Some(true) {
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
    fn cmd_shim_node_launchers_match_npm_bytes() {
        // Generated using cmd-shim 9.0.2 and a synthetic executable with
        // "#!/usr/bin/env node" in local scoped and global directories.
        let fixtures: Vec<(String, [String; 3])> =
            serde_json::from_str(include_str!("../tests/fixtures/node-shims.json")).unwrap();
        for (target, expected) in fixtures {
            let root = tempfile::tempdir().unwrap();
            let files = ["app", "app.cmd", "app.ps1"].map(|name| root.path().join(name));
            install_shims(&files, &target, false).unwrap();
            for (path, content) in files.iter().zip(expected) {
                assert_eq!(fs::read(path).unwrap(), content.as_bytes());
            }
        }
    }

    #[test]
    fn legacy_launchers_are_reused_only_for_the_same_target() {
        let root = tempfile::tempdir().unwrap();
        let files = ["app", "app.cmd", "app.ps1"].map(|name| root.path().join(name));
        let target = r"..\pkg\hello.js";
        for (file, content) in files.iter().zip(super::legacy_scripts(target)) {
            fs::write(file, content).unwrap();
        }
        install_shims(&files, target, false).unwrap();
        let err = install_shims(&files, r"..\other\hello.js", false).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        for (file, content) in files.iter().zip(super::legacy_scripts(target)) {
            assert_eq!(fs::read(file).unwrap(), content.as_bytes());
        }
        install_shims(&files, target, true).unwrap();
        for (file, content) in files.iter().zip(scripts(target)) {
            assert_eq!(fs::read(file).unwrap(), content.as_bytes());
        }
    }

    #[test]
    fn reject_metacharacters_before_creating_any_launcher() {
        let root = tempfile::tempdir().unwrap();
        let files = ["app", "app.cmd", "app.ps1"].map(|name| root.path().join(name));
        for bad in ['"', '\'', '\n', '&', '|', '$', '%', '^', ';', '!', '`'] {
            let target = format!("node_modules/pkg/{bad}bin.js");
            let err = install_shims(&files, &target, true).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput);
        }
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn reinstall_windows_shims() {
        let root = tempfile::tempdir().unwrap();
        let files = ["hello", "hello.cmd", "hello.ps1"].map(|name| root.path().join(name));
        let target = r"node_modules\pkg\hello.js";
        install_shims(&files, target, false).unwrap();
        for (file, (path, args)) in files.iter().zip([
            ("node_modules/pkg/hello.js", r#""$@""#),
            (r"%dp0%\node_modules\pkg\hello.js", "%*"),
            (r"$basedir/node_modules/pkg/hello.js", "$args"),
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

    #[cfg(unix)]
    #[test]
    fn link_errors() {
        use std::io::Error;
        for code in [2, 13] {
            assert!(
                super::link_stat(Err(Error::from_raw_os_error(code)))
                    .unwrap()
                    .is_none()
            );
        }
        let err = super::link_stat(Err(Error::from_raw_os_error(1))).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(1));
    }

    #[cfg(unix)]
    #[test]
    fn destination_race() {
        let root = tempfile::tempdir().unwrap();
        let link = root.path().join("racecar");
        let target = std::path::Path::new("pkg/hello.js");
        // Deterministically inject the competing link between stat and creation.
        assert!(
            super::link_stat(fs::symlink_metadata(&link))
                .unwrap()
                .is_none()
        );
        std::os::unix::fs::symlink("other", &link).unwrap();
        assert_eq!(
            super::create_link(target, &link, false).unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
        super::create_link(target, &link, true).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), target);
        // Two callers sharing one bin-links operation never clobber each other.
        let mut links = crate::BinLinks::default();
        let pkg = serde_json::json!({"bin":{"racecar":"hello.js"}});
        for name in ["pkg", "otherpkg"] {
            let dir = root.path().join("node_modules").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("hello.js"), "#!/bin/sh\n").unwrap();
            let result = links.link(&dir, &pkg, false, false, true).unwrap();
            assert_eq!(result.is_empty(), name == "otherpkg");
        }
        assert_eq!(
            fs::read_link(root.path().join("node_modules/.bin/racecar")).unwrap(),
            std::path::Path::new("../pkg/hello.js")
        );
    }

    #[test]
    fn windows_conflict_checks() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["foo", "foo.cmd", "foo.ps1"].map(|name| tmp.path().join(name));
        let target = r"node_modules\foo";
        install_shims(&paths, target, false).unwrap();
        install_shims(&paths, target, false).unwrap();
        assert_eq!(
            install_shims(&paths, r"node_modules\bar", false)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        fs::write(&paths[0], "not a shim").unwrap();
        assert_eq!(
            install_shims(&paths, target, false).unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
        fs::remove_file(&paths[0]).unwrap();
        fs::create_dir(&paths[0]).unwrap();
        assert_eq!(
            install_shims(&paths, target, false).unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn shim_stat_errors() {
        let err = super::inspect_shim(
            ["hello"; 2],
            Err(std::io::Error::from_raw_os_error(1)),
            || panic!(),
        )
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(1));
    }

    #[test]
    fn shim_disappears_during_read() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["hello", "hello.cmd", "hello.ps1"].map(|name| tmp.path().join(name));
        let target = r"..\pkg\hello.js";
        install_shims(&paths, target, false).unwrap();
        for (path, script) in paths.iter().zip(scripts(target)) {
            let stat = fs::symlink_metadata(path);
            fs::remove_file(path).unwrap();
            assert_eq!(
                super::inspect_shim([script.as_str(); 2], stat, || fs::read(path)).unwrap(),
                None
            );
        }
        install_shims(&paths, target, false).unwrap();
        for path in paths {
            assert!(path.is_file());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_ne!(path.metadata().unwrap().permissions().mode() & 0o100, 0);
            }
        }
    }

    #[test]
    fn unknown_shim_read_error() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["hello", "hello.cmd", "hello.ps1"].map(|name| tmp.path().join(name));
        let target = r"..\pkg\hello.js";
        install_shims(&paths, target, false).unwrap();
        for (path, script) in paths.iter().zip(scripts(target)) {
            let meta = fs::symlink_metadata(path);
            let error = super::inspect_shim([script.as_str(); 2], meta, || {
                Err(std::io::Error::other("ELDERGAWDS"))
            })
            .unwrap_err();
            assert_eq!(error.to_string(), "ELDERGAWDS");
        }
    }
}
