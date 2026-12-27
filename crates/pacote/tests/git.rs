//! Local fixtures covering pacote/lib/git.js resolution and pinning.
use modpkg_config::Config;
use modpkg_npm_package_arg::{PackageSpec, resolve as parse};
use modpkg_pacote::git::{manifest, matches_origin, resolve, tarball};
use std::{fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("empty"))
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
fn commit(dir: &Path, package: &str) -> String {
    fs::write(dir.join("package.json"), package).unwrap();
    git(dir, &["add", "--", "package.json"]);
    git(dir, &["commit", "-m", "fixture"]);
    git(dir, &["rev-parse", "HEAD"])
}
fn spec(raw: &str) -> PackageSpec {
    parse(Some("example"), raw, Path::new(".")).unwrap()
}
fn local(dir: &Path) -> String {
    git(dir, &["init", "--quiet", "--template=", "-b", "main"]);
    let url = dir.to_str().unwrap().replace('\\', "/").replace(' ', "%20");
    format!("git+file:///{}", url.trim_start_matches('/'))
}

#[test]
fn pins_branches_tags_and_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let url = local(d);
    let cfg = Config::default();
    let first = commit(
        d,
        r#"{"name":"example","version":"1.0.0","integrity":"untrusted","link":true}"#,
    );
    git(d, &["tag", "-a", "v1.0.0", "-m", "annotated"]);
    let second = commit(d, r#"{"name":"example","version":"2.0.0"}"#);
    git(d, &["tag", "release-v2.0.0"]);
    for (selector, expected) in [
        ("", &second),
        ("#main", &second),
        ("#v1.0.0", &first),
        ("#semver:^1.0.0", &first),
        ("#semver:^2", &second),
    ] {
        let request = spec(&format!("{url}{selector}"));
        let resolved = resolve(&cfg, &request).unwrap();
        assert!(resolved.ends_with(&format!("#{expected}")), "{resolved}");
        assert!(matches_origin(&request, &resolved));
    }
    let pinned = spec(&format!("{url}#{first}"));
    let doc = manifest(&cfg, &pinned).unwrap();
    assert_eq!(doc["version"], "1.0.0");
    assert!(doc.get("integrity").is_none() && doc.get("link").is_none());
    assert!(!matches_origin(&pinned, &format!("{url}#{second}")));
    let data = tarball(&cfg, doc["resolved"].as_str().unwrap()).unwrap();
    let out = tempfile::tempdir().unwrap();
    modpkg_pacote::extract(&data, out.path()).unwrap();
    let pkg: serde_json::Value =
        serde_json::from_slice(&fs::read(out.path().join("package.json")).unwrap()).unwrap();
    assert_eq!(pkg["version"], "1.0.0");
    assert!(!out.path().join(".git").exists());
    assert!(tarball(&cfg, &format!("{url}#main")).is_err());
    assert!(tarball(&cfg, &format!("{url}#{}", "a".repeat(40))).is_err());
    assert!(resolve(&cfg, &spec(&format!("{url}#missing"))).is_err());
}
#[test]
fn pins_are_origin_bound() {
    let sha = "a".repeat(40);
    let hosted = spec(&format!("github:example/project#{sha}"));
    let pinned = resolve(&Config::default(), &hosted).unwrap();
    assert_eq!(
        pinned,
        format!("git+https://github.com/example/project.git#{sha}")
    );
    assert!(matches_origin(&hosted, &pinned));
    assert!(!matches_origin(
        &hosted,
        &pinned.replace("github.com", "other.invalid")
    ));
    assert!(!matches_origin(
        &hosted,
        &format!("git+file:///tmp/example#{sha}")
    ));
    for invalid in [
        "-x",
        "ext::bad",
        "ssh://git@example.invalid/repo",
        "http://example.invalid/repo",
        "https://user:pass@example.invalid/repo",
        "file://remote.invalid/repo",
    ] {
        assert!(modpkg_git::validate_remote(invalid).is_err());
    }
    assert!(
        modpkg_git::revs("https://example.invalid/repo", true)
            .unwrap_err()
            .to_string()
            .contains("ENOTCACHED")
    );
}
#[test]
fn reject_unsupported_preparation() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let url = local(d);
    let sha = commit(
        d,
        r#"{"name":"example","version":"1.0.0","scripts":{"prepare":"unsupported fixture script"}}"#,
    );
    let result = tarball(&Config::default(), &format!("{url}#{sha}")).unwrap_err();
    assert!(result.to_string().contains("ENOTSUP"), "{result}");
}
#[test]
#[cfg(unix)]
fn reject_links() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let url = local(d);
    std::os::unix::fs::symlink("package.json", d.join("link")).unwrap();
    git(d, &["add", "link"]);
    let sha = commit(d, r#"{"name":"example","version":"1.0.0"}"#);
    let result = tarball(&Config::default(), &format!("{url}#{sha}")).unwrap_err();
    assert!(result.to_string().contains("ENOTSUP"), "{result}");
}

#[test]
fn github_ssh_lock_requires_exact_origin_and_commit() {
    let sha = "d04e707a1292928d50163ff7545e45c3e84c5ec3";
    let request = spec(&format!("github:uNetworking/uWebSockets.js#{sha}"));
    let lock = format!("git+ssh://git@github.com/uNetworking/uWebSockets.js.git#{sha}");
    assert!(matches_origin(&request, &lock));
    assert_eq!(
        modpkg_hosted_git_info::github_lock_remote(lock.split_once('#').unwrap().0).unwrap(),
        "https://github.com/uNetworking/uWebSockets.js.git"
    );
    for invalid in [
        lock.replace(sha, "HEAD"),
        lock.replace(sha, &"a".repeat(40)),
        lock.replace("github.com", "github.com.invalid"),
        lock.replace("github.com", "github.com:22"),
        lock.replace("git@", "user@"),
        lock.replace("git@", "git:secret@"),
        lock.replace("uNetworking", "unrelated"),
        lock.replace("uNetworking", "other/../uNetworking"),
        lock.replace("uNetworking", "%75Networking"),
        lock.replace(".git#", ".git?ref=x#"),
    ] {
        assert!(!matches_origin(&request, &invalid), "{invalid}");
    }
}
