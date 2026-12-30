//! Selected upstream cases from get-node-modules, bin-target, get-paths, fix-bin, link-gently.
use modpkg_bin_links::{BinLinks, bin_target, fix_bin, get_node_modules, get_paths, get_prefix};
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn scoped_and_unscoped_paths() {
    // Repeat both paths as in the upstream memoization check.
    for name in ["foo", "@foo/bar", "foo", "@foo/bar"] {
        let path = Path::new("/path/to/node_modules").join(name);
        assert_eq!(
            get_node_modules(&path).unwrap(),
            Path::new("/path/to/node_modules")
        );
        assert_eq!(get_prefix(&path).unwrap(), Path::new("/path/to"));
        assert_eq!(
            bin_target(&path, false).unwrap(),
            Path::new("/path/to/node_modules/.bin")
        );
        assert_eq!(
            bin_target(&path, true).unwrap(),
            if cfg!(windows) {
                Path::new("/path/to")
            } else {
                Path::new("/path/bin")
            }
        );
    }
}

#[test]
fn normalize_bin_keys() {
    let pkg = json!({"name":"evil","bin":{
        "../../sentinel":"bin/sentinel.js","/tmp/absolute":"bin/absolute.js",
        r"..\..\windows":"bin/windows.js",r"C:\outside\drive":"bin/drive.js","invalid":123
    }});
    let original = pkg.clone();
    let path = Path::new("/path/to/project/node_modules/evil");
    let target = bin_target(path, false).unwrap();
    let expected: Vec<_> = ["sentinel", "absolute", "windows", "drive"]
        .into_iter()
        .flat_map(|name| {
            let mut paths = vec![target.join(name)];
            if cfg!(windows) {
                paths.push(target.join(format!("{name}.cmd")));
                paths.push(target.join(format!("{name}.ps1")));
            }
            paths
        })
        .collect();
    assert_eq!(get_paths(path, &pkg, false, false).unwrap(), expected);
    assert_eq!(pkg, original);
}

#[test]
fn windows_hashbang() {
    let cwd = tempfile::tempdir().unwrap();
    let file = cwd.path().join("whb");
    for newline in ["\r\n", "\n"] {
        fs::write(
            &file,
            format!("#!/usr/bin/env node{newline}console.log('hello')\r\n"),
        )
        .unwrap();
        fix_bin(&file).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "#!/usr/bin/env node\nconsole.log('hello')\r\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(fs::metadata(&file).unwrap().permissions().mode() & 0o100, 0);
        }
    }
}

#[test]
fn missing_or_duplicate_bin() {
    let cwd = tempfile::tempdir().unwrap();
    let path = cwd.path().join("node_modules/@scope/foo");
    fs::create_dir_all(&path).unwrap();
    let pkg = json!({"name":"@scope/foo","bin":"index.js"});
    let mut links = BinLinks::default();
    assert!(
        links
            .link(&path, &pkg, false, false, false)
            .unwrap()
            .is_empty()
    );
    links.reset_seen();
    fs::write(path.join("index.js"), "#!/usr/bin/env node\n").unwrap();
    assert!(
        links
            .link(&path, &pkg, true, false, true)
            .unwrap()
            .is_empty()
    );
    let result = links.link(&path, &pkg, false, false, false).unwrap();
    assert_eq!(result, get_paths(&path, &pkg, false, false).unwrap());
    for file in &result {
        assert!(file.is_file());
    }
    assert!(
        links
            .link(&path, &pkg, false, false, true)
            .unwrap()
            .is_empty()
    );
    #[cfg(unix)]
    assert_eq!(
        fs::read_link(&result[0]).unwrap(),
        Path::new("../@scope/foo/index.js")
    );
}

#[cfg(unix)]
#[test]
fn protect_unrelated_global_files() {
    let cwd = tempfile::tempdir().unwrap();
    let path = cwd.path().join("lib/node_modules/foo");
    fs::create_dir_all(&path).unwrap();
    let dest = cwd.path().join("bin/foo");
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(path.join("index.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(&dest, "preserve").unwrap();
    let pkg = json!({"name":"foo","bin":"index.js","man":["foo.1.gz"]});
    let err = BinLinks::default()
        .link(&path, &pkg, true, true, false)
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&dest).unwrap(), "preserve");
    assert_eq!(
        get_paths(&path, &pkg, true, true).unwrap(),
        vec![dest, cwd.path().join("share/man/man1/foo.1.gz")]
    );
}

// npm/bin-links v7.0.1 test/link-gently.js:7,93, with a renamed script.
// A stale link is owned by its lexical package, even if dangling.
#[cfg(unix)]
#[test]
fn global_upgrade_replaces_only_its_own_stale_link() {
    use std::os::unix::fs::symlink;

    let cwd = tempfile::tempdir().unwrap();
    let path = cwd.path().join("lib/node_modules/pk");
    let dest = cwd.path().join("bin/hello");
    fs::create_dir_all(&path).unwrap();
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(path.join("hello.js"), "#!/usr/bin/env node\n").unwrap();
    let pkg = json!({"name":"pk","bin":{"hello":"hello.js"}});
    let install = || BinLinks::default().link(&path, &pkg, true, true, false);
    let target = Path::new("../lib/node_modules/pk/hello.js");
    for old in [
        "../lib/node_modules/pk/old.js",
        "../lib/node_modules/pk/./hello.js",
    ] {
        symlink(old, &dest).unwrap();
        let linked = install().unwrap();
        assert_eq!(linked.as_slice(), std::slice::from_ref(&dest));
        assert_eq!(
            fs::read_link(&dest).unwrap().as_os_str(),
            target.as_os_str()
        );
        assert!(install().unwrap().is_empty());
        fs::remove_file(&dest).unwrap();
    }
    // A sibling may refer back into this package. Following that second
    // link would make the sibling look like an owned launcher.
    let sibling = cwd.path().join("lib/node_modules/pkg");
    fs::create_dir(&sibling).unwrap();
    symlink(path.join("hello.js"), sibling.join("alias.js")).unwrap();
    for other in [
        "../lib/node_modules/pkg/alias.js",
        "../lib/node_modules/pkg/old.js",
        "../lib/node_modules/pk/../pkg/old.js",
    ] {
        symlink(other, &dest).unwrap();
        let error = install().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_link(&dest).unwrap(), Path::new(other));
        fs::remove_file(&dest).unwrap();
    }
}

// npm/bin-links v7.0.1 test/get-paths.js and lib/get-paths.js:
// each command precedes its Windows shims, with numeric keys first.
#[test]
fn planned_shims_stay_grouped_by_normalized_command() {
    use modpkg_bin_links::Platform;

    let path = "/src/node_modules/@scope/pkg";
    let pkg = json!({"bin":{"tool.js":"cli.js","10":"a","2":"b"}});
    let windows = Platform::Windows
        .rendered_paths(path, &pkg, false, false)
        .unwrap();
    let posix = Platform::Posix
        .rendered_paths(path, &pkg, false, false)
        .unwrap();
    assert_eq!(windows.len(), 9);
    assert_eq!(posix.len(), 3);
    for (index, key) in ["2", "10", "tool.js"].iter().enumerate() {
        let base = format!(r"\src\node_modules\.bin\{key}");
        assert_eq!(windows[index * 3], base);
        assert_eq!(windows[index * 3 + 1], format!("{base}.cmd"));
        assert_eq!(windows[index * 3 + 2], format!("{base}.ps1"));
        assert_eq!(posix[index], format!("/src/node_modules/.bin/{key}"));
    }
}

// npm/bin-links v7.0.1 test/get-paths.js, posix/global/top:
// "both", "nobin", and "badman", including compressed and nested pages.
#[test]
fn global_man_paths_validate_all_pages_before_returning_any() {
    use modpkg_bin_links::Platform;

    let path = "/usr/local/lib/node_modules/@scope/pkg";
    let planned = |pkg: &serde_json::Value| {
        Platform::Posix
            .rendered_paths(path, pkg, true, true)
            .unwrap()
    };
    let mut pkg = json!({
        "bin":{"foo":"bar"},
        "man":["docs/foo.1.gz","bar.12","docs/.3","docs/.5.gz"]
    });
    let expected = [
        "/usr/local/bin/foo",
        "/usr/local/share/man/man1/foo.1.gz",
        "/usr/local/share/man/man12/bar.12",
        "/usr/local/share/man/man/.3",
        "/usr/local/share/man/man/.5.gz",
    ];
    assert_eq!(planned(&pkg), expected);
    let no_bin = json!({"man":pkg["man"]});
    assert_eq!(planned(&no_bin), expected[1..]);
    for invalid in [
        ".1",
        "hello.txt",
        "bad\n.1",
        "bad\r.1",
        "bad\u{2028}.2.gz",
        "bad\u{2029}.2",
    ] {
        pkg["man"] = json!(["foo.1", invalid]);
        assert_eq!(planned(&pkg), ["/usr/local/bin/foo"], "{invalid:?}");
    }
}
