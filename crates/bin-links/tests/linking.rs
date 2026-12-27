//! Filesystem translations of npm/bin-links v7.0.1 tests.
//! Exercise checks through BinLinks::link, which combines checking and linking.
use modpkg_bin_links::{BinLinks, bin_target, owned_paths};
use serde_json::json;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

fn package(root: &Path, name: &str) -> PathBuf {
    let prefix = if cfg!(windows) {
        root.to_owned()
    } else {
        root.join("lib")
    };
    let dir = prefix.join("node_modules").join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("hello.js"),
        "#!/usr/bin/env node\r\nconsole.log('hello')\r\n",
    )
    .unwrap();
    dir
}

#[test]
fn global_bin_formats() {
    for pkg in [
        json!({"name":"foo","bin":"hello.js"}),
        json!({"bin":{"foo":"hello.js"}}),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = package(temp.path(), "foo");
        let mut links = BinLinks::default();
        let paths = links.link(&dir, &pkg, true, true, false).unwrap();
        let target = bin_target(&dir, true).unwrap();
        assert_eq!(paths[0], target.join("foo"));
        assert_eq!(paths, owned_paths(&dir, &pkg).unwrap());
        assert!(paths.iter().all(|path| path.is_file()));
        assert!(
            links
                .link(&dir, &json!({}), true, true, false)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn global_conflict_checks() {
    for (top, global, force) in [
        (true, true, false),
        (true, true, true),
        (true, false, false),
        (false, true, false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = package(temp.path(), "foo");
        let target = bin_target(&dir, top).unwrap();
        fs::create_dir_all(&target).unwrap();
        let conflict = target.join("fail");
        fs::write(&conflict, "keep me").unwrap();
        let pkg = json!({"bin":{"foo":"hello.js","fail":"hello.js"}});
        let result = BinLinks::default().link(&dir, &pkg, top, global, force);
        if top && global && !force {
            assert_eq!(result.unwrap_err().kind(), ErrorKind::AlreadyExists);
        } else if top && !global {
            assert!(result.unwrap().is_empty());
            assert!(!target.join("foo").exists());
        } else {
            let paths = result.unwrap();
            assert!(paths.contains(&target.join("foo")));
            assert!(paths.contains(&conflict));
            assert_ne!(fs::read_to_string(conflict).unwrap(), "keep me");
            continue;
        }
        assert_eq!(fs::read_to_string(conflict).unwrap(), "keep me");
    }
}

#[test]
fn only_fix_linked_bin() {
    let temp = tempfile::tempdir().unwrap();
    let dir = package(temp.path(), "pkg");
    let other = package(temp.path(), "otherpkg");
    let pkg = json!({"bin":{"hello":"hello.js"}});
    let mut links = BinLinks::default();
    let paths = links.link(&dir, &pkg, true, true, false).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("hello.js")).unwrap(),
        "#!/usr/bin/env node\nconsole.log('hello')\r\n"
    );
    assert!(
        links
            .link(&other, &pkg, true, true, true)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fs::read_to_string(other.join("hello.js")).unwrap(),
        "#!/usr/bin/env node\r\nconsole.log('hello')\r\n"
    );
    assert_eq!(owned_paths(&dir, &pkg).unwrap(), paths);
    links.reset_seen();
    assert_eq!(links.link(&other, &pkg, true, true, true).unwrap(), paths);
    assert_eq!(owned_paths(&other, &pkg).unwrap(), paths);
    assert!(owned_paths(&dir, &pkg).unwrap().is_empty());
}

#[test]
fn package_ownership() {
    let temp = tempfile::tempdir().unwrap();
    let dir = package(temp.path(), "pkg");
    let pkg = json!({"bin":{"hello":"hello.js"}});
    let target = bin_target(&dir, true).unwrap();
    let mut links = BinLinks::default();
    let paths = links.link(&dir, &pkg, true, true, false).unwrap();
    assert_eq!(paths[0], target.join("hello"));
    #[cfg(windows)]
    {
        links.reset_seen();
        assert_eq!(links.link(&dir, &pkg, true, true, false).unwrap(), paths);
    }
    #[cfg(unix)]
    {
        assert_eq!(
            fs::read_link(&paths[0]).unwrap(),
            Path::new("../lib/node_modules/pkg/hello.js")
        );
        links.reset_seen();
        assert!(
            links
                .link(&dir, &pkg, true, true, false)
                .unwrap()
                .is_empty()
        );
    }
    for name in ["pk", "otherpkg"] {
        let other = package(temp.path(), name);
        links.reset_seen();
        assert_eq!(
            links
                .link(&other, &pkg, true, true, false)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert!(owned_paths(&other, &pkg).unwrap().is_empty());
        assert_eq!(owned_paths(&dir, &pkg).unwrap(), paths);
        if name == "otherpkg" {
            links.reset_seen();
            assert_eq!(links.link(&other, &pkg, true, true, true).unwrap(), paths);
            assert_eq!(owned_paths(&other, &pkg).unwrap(), paths);
        }
    }
    fs::create_dir(target.join("dir")).unwrap();
    fs::write(target.join("file"), "preserve").unwrap();
    for key in ["dir", "file"] {
        links.reset_seen();
        let existing = json!({"bin":{(key):"hello.js"}});
        assert_eq!(
            links
                .link(&dir, &existing, true, true, false)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
    }
    assert_eq!(fs::read_to_string(target.join("file")).unwrap(), "preserve");
    let missing = json!({"bin":{"missing":"missing.js"}});
    assert!(
        links
            .link(&dir, &missing, true, true, false)
            .unwrap()
            .is_empty()
    );
    assert!(!target.join("missing").exists());
    assert!(!target.join("missing.cmd").exists());
}

#[cfg(windows)]
#[test]
fn windows_shim_set() {
    let temp = tempfile::tempdir().unwrap();
    let dir = package(temp.path(), "@scope/pkg");
    let pkg = json!({"bin":{"hello":"hello.js"}});
    let target = temp.path();
    let mut links = BinLinks::default();
    let paths = links.link(&dir, &pkg, true, true, false).unwrap();
    assert_eq!(
        paths,
        [
            target.join("hello"),
            target.join("hello.cmd"),
            target.join("hello.ps1")
        ]
    );
    for (file, (script, args)) in paths.iter().zip([
        ("node_modules/@scope/pkg/hello.js", r#""$@""#),
        (r"%~dp0node_modules\@scope\pkg\hello.js", "%*"),
        (r"$PSScriptRoot\node_modules\@scope\pkg\hello.js", "@args"),
    ]) {
        let contents = fs::read_to_string(file).unwrap();
        assert!(contents.contains(script));
        assert!(contents.contains(args));
    }
    for path in &paths {
        fs::remove_file(path).unwrap();
    }
    for file in &paths {
        fs::write(file, "not a shim").unwrap();
        links.reset_seen();
        assert_eq!(
            links
                .link(&dir, &pkg, true, true, false)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "not a shim");
        assert_eq!(paths.iter().filter(|p| p.exists()).count(), 1);
        assert!(owned_paths(&dir, &pkg).unwrap().is_empty());
        links.reset_seen();
        assert_eq!(links.link(&dir, &pkg, true, true, true).unwrap(), paths);
        assert_eq!(owned_paths(&dir, &pkg).unwrap(), paths);
        for path in &paths {
            fs::remove_file(path).unwrap();
        }
    }
}
