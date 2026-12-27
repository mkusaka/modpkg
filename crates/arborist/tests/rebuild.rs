//! Ports of workspaces/arborist/test/arborist/rebuild.js with local files.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::{fs, path::Path};

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"),json!({"name":"@isaacs/dep-installed-without-bin-link","dependencies":{"semver":"^7.3.2","mkdirp":"^1.0.4"}}).to_string()).unwrap();
    for (name, version, bin, entry) in [
        ("mkdirp", "1.0.4", json!("bin/cmd.js"), "bin/cmd.js"),
        (
            "semver",
            "7.3.2",
            json!({"semver":"./bin/semver.js"}),
            "bin/semver.js",
        ),
    ] {
        let path = tmp.path().join("node_modules").join(name);
        fs::create_dir_all(path.join("bin")).unwrap();
        fs::write(
            path.join("package.json"),
            json!({"name":name,"version":version,"bin":bin}).to_string(),
        )
        .unwrap();
        fs::write(path.join(entry), "#!/usr/bin/env node\n").unwrap();
    }
    tmp
}

fn assert_linked(root: &Path, name: &str, expected: bool) {
    let path = root.join("node_modules/.bin").join(name);
    assert_eq!(path.is_file(), expected, "{}", path.display());
}

#[test]
fn rebuild_links_all_bins() {
    let tmp = fixture();
    Arborist::new(tmp.path())
        .rebuild(Default::default(), &[])
        .unwrap();
    assert_linked(tmp.path(), "semver", true);
    assert_linked(tmp.path(), "mkdirp", true);
}

#[test]
fn rebuild_links_selected_bin() {
    let tmp = fixture();
    Arborist::new(tmp.path())
        .rebuild(Default::default(), &["semver".into()])
        .unwrap();
    assert_linked(tmp.path(), "semver", true);
    assert_linked(tmp.path(), "mkdirp", false);
}

#[test]
fn rebuild_no_matching_nodes() {
    let tmp = fixture();
    Arborist::new(tmp.path())
        .rebuild_filtered(Default::default(), |_, _| false)
        .unwrap();
    assert_linked(tmp.path(), "semver", false);
    assert_linked(tmp.path(), "mkdirp", false);
}

#[test]
fn rebuild_skip_bin_links() {
    let tmp = fixture();
    let options = ReifyOptions {
        no_bin_links: true,
        ..Default::default()
    };
    Arborist::new(tmp.path()).rebuild(options, &[]).unwrap();
    assert_linked(tmp.path(), "semver", false);
    assert_linked(tmp.path(), "mkdirp", false);
}

// Reduced from google-github-actions/ssh-compute. The archive's package.json
// supplies directories.bin while the registry manifest already lists binaries.
#[test]
fn directories_bin_in_archive_is_expanded_for_ci_and_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let pkg = json!({"name":"app","dependencies":{"sshpk":"1"}});
    let lock = json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/sshpk":{"version":"1.18.0","bin":{"sshpk-sign":"bin/sshpk-sign","sshpk-conv":"bin/sshpk-conv"}}}});
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(path);
    arb.reify(|_, dest| {
        fs::create_dir(dest.join("bin")).unwrap();
        fs::write(
            dest.join("package.json"),
            r#"{"name":"sshpk","version":"1.18.0","directories":{"bin":"./bin"}}"#,
        )
        .unwrap();
        for name in ["sshpk-sign", "sshpk-conv", ".ignored"] {
            fs::write(dest.join("bin").join(name), "#!/usr/bin/env node\n").unwrap();
        }
        Ok(())
    })
    .unwrap();
    assert_linked(path, "sshpk-sign", true);
    assert_linked(path, "sshpk-conv", true);
    assert_linked(path, ".ignored", false);
    fs::remove_dir_all(path.join("node_modules/.bin")).unwrap();
    arb.rebuild(Default::default(), &[]).unwrap();
    assert_linked(path, "sshpk-sign", true);
    assert_linked(path, "sshpk-conv", true);
}

#[test]
fn directories_bin_must_remain_in_package() {
    let tmp = fixture();
    fs::write(
        tmp.path().join("node_modules/semver/package.json"),
        r#"{"name":"semver","directories":{"bin":"../mkdirp/bin"}}"#,
    )
    .unwrap();
    let err = Arborist::new(tmp.path())
        .rebuild(Default::default(), &[])
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDPACKAGEDATA");
    assert_linked(tmp.path(), "cmd.js", false);
}
