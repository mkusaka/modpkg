//! In-project file specs in npm/cli lib/commands/cache.js and pacote/lib/fetcher.js.
use modpkg_cacache::entry_index;
use std::{fs, path::Path, process::Command};

const TGZ: &[u8] = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");

fn add(dir: &Path, spec: &str, success: bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_cache", dir.join("cache"))
        .args(["cache", "add", spec, "--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{spec}: {output:?}");
    assert!(output.stdout.is_empty());
}

#[test]
fn named_and_relative_tarballs_publish_one_reusable_key() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let cache = dir.join("cache/_cacache");
    let file = dir.join("pkg.tgz");
    fs::write(&file, TGZ).unwrap();
    let key = "pacote:tarball:file:pkg.tgz";
    for spec in ["./pkg.tgz", "renamed@file:./pkg.tgz", "file:pkg.tgz"] {
        add(dir, spec, true);
        let entries = entry_index::ls(&cache).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[key]["size"], TGZ.len());
        assert_eq!(entry_index::get(&cache, key).unwrap(), TGZ);
    }
    fs::write(&file, b"not an archive").unwrap();
    add(dir, "./pkg.tgz", false);
    fs::remove_file(file).unwrap();
    assert_eq!(entry_index::get(&cache, key).unwrap(), TGZ);
}

#[test]
fn invalid_or_external_archives_do_not_create_index_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("app");
    fs::create_dir(&project).unwrap();
    fs::write(tmp.path().join("external.tgz"), TGZ).unwrap();
    fs::write(project.join("bad.tgz"), b"broken").unwrap();
    for spec in ["../external.tgz", "file:missing.tgz", "./bad.tgz"] {
        add(&project, spec, false);
    }
    let cache = project.join("cache/_cacache");
    assert!(entry_index::ls(&cache).unwrap().is_empty());
}
