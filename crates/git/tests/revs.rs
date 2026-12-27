//! Port of npm/git test/revs.js using an isolated local repository.
use modpkg_git::{revs, valid_sha};
use std::{fs, process::Command};
use url::Url;

#[test]
fn head_and_explicit_latest() {
    let repo = tempfile::tempdir().unwrap();
    let path = repo.path();
    let url = Url::from_directory_path(path).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(path)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_GLOBAL", path.join("empty"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
    };
    git(&["init", "--quiet", "--template=", "-b", "main"]);
    for (name, value, tags) in [
        ("foo", "bar", &["asdf"][..]),
        ("bar", "foo", &["quux"][..]),
        (
            "bob",
            "obo",
            &["version-1.2.3", "699007199254740992.0.0"][..],
        ),
        ("gleep", "glorp", &["69.42.0"][..]),
    ] {
        fs::write(path.join(name), value).unwrap();
        git(&["add", name]);
        git(&["commit", "-m", name]);
        for tag in tags {
            git(&["tag", "-a", tag, "-m", tag]);
        }
    }
    let initial = revs(url.as_str(), true).unwrap();
    assert_eq!(initial.dist_tags.len(), 2);
    assert_eq!(initial.dist_tags["HEAD"], "69.42.0");
    assert_eq!(initial.dist_tags["latest"], "69.42.0");
    git(&["branch", "latest", "version-1.2.3"]);
    let mut cache = modpkg_git::RevCache::default();
    let r = cache.get(url.as_str(), true, true).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &r,
        &cache.get(url.as_str(), true, false).unwrap()
    ));
    assert_eq!(*r, revs(url.as_str(), true).unwrap());
    assert_eq!(r.dist_tags["HEAD"], "69.42.0");
    assert_eq!(r.dist_tags["latest"], "1.2.3");
    assert_eq!(r.versions["1.2.3"], r.refs["version-1.2.3"]);
    assert_eq!(r.versions["1.2.3"].sha, r.refs["latest"].sha);
    for name in [
        "latest",
        "main",
        "699007199254740992.0.0",
        "asdf",
        "quux",
        "version-1.2.3",
    ] {
        let doc = &r.refs[name];
        assert_eq!(doc.reference, name);
        assert!(valid_sha(&doc.sha));
        assert_eq!(
            doc.kind,
            if matches!(name, "latest" | "main") {
                "branch"
            } else {
                "tag"
            }
        );
    }
    for (sha, refs) in &r.shas {
        for name in refs {
            assert_eq!(&r.refs[name].sha, sha);
        }
    }
}

#[test]
fn cache_skips_second_remote_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("fixture");
    fs::create_dir(&root).unwrap();
    let url = Url::from_directory_path(&root).unwrap();
    let status = Command::new("git")
        .current_dir(&root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("no-config"))
        .args(["init", "--bare", "--template=", "-b", "main"])
        .status()
        .unwrap();
    assert!(status.success());
    let mut cache = modpkg_git::RevCache::default();
    let first = cache.get(url.as_str(), true, false).unwrap();
    fs::rename(&root, dir.path().join("hidden")).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &cache.get(url.as_str(), true, false).unwrap()
    ));
    assert!(cache.get(url.as_str(), true, true).is_err());
}
