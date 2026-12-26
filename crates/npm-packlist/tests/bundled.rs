//! npm-packlist/test/bundled*.js and global-ignore-file.js.
use modpkg_npm_packlist::{packlist, packlist_with_global};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn write(root: &Path, location: &str, pkg: &Value, files: &[&str]) {
    let dir = root.join(location);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    for path in files {
        let file = dir.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "content").unwrap()
    }
}

#[test]
fn bundled_dependencies_and_missing_optional() {
    for spelling in ["bundleDependencies", "bundledDependencies"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = json!({"name":"test-package","version":"3.1.4","main":"elf.js","dependencies":{"history":"1.0.0"},(spelling):["history"]});
        write(root, "", &pkg, &["elf.js", ".npmrc"]);
        write(
            root,
            "node_modules/history",
            &json!({"name":"history","version":"1.0.0","main":"index.js","optionalDependencies":{"optionalDep":"^1.0.0"}}),
            &["index.js", ".npmrc"],
        );
        assert_eq!(
            packlist(root, &pkg).unwrap(),
            [
                "elf.js",
                "node_modules/history/index.js",
                "node_modules/history/package.json",
                "package.json"
            ]
        );
    }
}

#[test]
fn cyclic_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","version":"1.0.0","main":"index.js","dependencies":{"a":"1.0.0"},"bundleDependencies":["a"]});
    write(root, "", &pkg, &["index.js"]);
    for (name, dep) in [("a", "b"), ("b", "a")] {
        write(
            root,
            &format!("node_modules/{name}"),
            &json!({"name":name,"version":"1.0.0","main":"index.js","dependencies":{(dep):"1.0.0"}}),
            &["index.js"],
        );
    }
    assert_eq!(
        packlist(root, &pkg).unwrap(),
        [
            "index.js",
            "node_modules/a/index.js",
            "node_modules/b/index.js",
            "node_modules/a/package.json",
            "node_modules/b/package.json",
            "package.json"
        ]
    );
}

#[test]
fn bundled_files_directory_glob() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","version":"1.0.0","main":"index.js","dependencies":{"bundled":"1.0.0"},"bundleDependencies":["bundled"]});
    write(root, "", &pkg, &["index.js"]);
    write(
        root,
        "node_modules/bundled",
        &json!({"name":"bundled","version":"1.0.0","files":["dist-*"]}),
        &[
            "dist-cjs/index.js",
            "dist-es/index.js",
            "dist-other.js",
            "should-not-pack.js",
        ],
    );
    let mut files = packlist(root, &pkg).unwrap();
    files.sort();
    assert_eq!(
        files,
        [
            "index.js",
            "node_modules/bundled/dist-cjs/index.js",
            "node_modules/bundled/dist-es/index.js",
            "node_modules/bundled/dist-other.js",
            "node_modules/bundled/package.json",
            "package.json"
        ]
    );
}

#[test]
fn global_rules_and_local_exceptions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("pkg");
    let ignore = tmp.path().join("global-ignore");
    let pkg = json!({"name":"a","version":"1.0.0"});
    write(
        &root,
        "",
        &pkg,
        &[
            "foo.iml",
            "index.js",
            ".idea/workspace.xml",
            "sub/foo.iml",
            "sub/keep.js",
            "scratch.tmp",
        ],
    );
    fs::write(root.join(".npmignore"), "*.tmp\n").unwrap();
    let list = |pkg: &Value| packlist_with_global(&root, pkg, Some(&ignore)).unwrap();
    assert!(list(&pkg).contains(&"foo.iml".into()));
    fs::write(&ignore, "*.iml\n.idea/\n").unwrap();
    assert_eq!(list(&pkg), ["index.js", "sub/keep.js", "package.json"]);
    assert_eq!(
        list(&json!({"files":["sub"]})),
        ["sub/foo.iml", "sub/keep.js", "package.json"]
    );
}

#[test]
fn global_rules_do_not_apply_to_bundles() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("pkg");
    let ignore = tmp.path().join("global-ignore");
    fs::write(&ignore, "*.iml\n").unwrap();
    let pkg = json!({"name":"f","version":"1.0.0","dependencies":{"dep":"1.0.0"},"bundleDependencies":["dep"]});
    write(&root, "", &pkg, &["foo.iml"]);
    write(
        &root,
        "node_modules/dep",
        &json!({"name":"dep","version":"1.0.0"}),
        &["keep.iml"],
    );
    let files = packlist_with_global(&root, &pkg, Some(&ignore)).unwrap();
    assert_eq!(
        files,
        [
            "node_modules/dep/keep.iml",
            "node_modules/dep/package.json",
            "package.json"
        ]
    );
}
