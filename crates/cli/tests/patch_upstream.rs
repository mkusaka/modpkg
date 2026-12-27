//! npm/cli test/lib/commands/patch.js using isolated, offline projects.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn write(dir: &Path, path: &str, v: Value) {
    let target = dir.join(path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, v.to_string()).unwrap();
}
fn project(patches: Value) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "package.json",
        json!({"name":"root","version":"1.0.0","patchedDependencies":patches}),
    );
    d
}
fn run(dir: &Path, args: &[&str], error: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("npm_config_offline", "true")
        .env("npm_config_cache", dir.join("cache"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), error.is_empty(), "{args:?}: {out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(error),
        "{args:?}: expected {error}, got {stderr}"
    );
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn usage_and_missing() {
    let d = project(json!({}));
    let p = d.path();
    for cmd in ["add", "commit", "rm", "update"] {
        run(p, &["patch", cmd], "EUSAGE");
    }
    run(p, &["patch"], "EUSAGE");
    run(
        p,
        &["patch", "add", "file:./dep-tarball"],
        "EPATCHNONREGISTRY",
    );
    run(p, &["patch", "add", "foo"], "EPATCHNOTINSTALLED");
    run(p, &["patch", "rm", "foo"], "EPATCHNOTFOUND");
    run(p, &["patch", "commit", "missing"], "EPATCHNOEDITDIR");
    write(p, "edit/package.json", json!({"name":"no-version"}));
    run(p, &["patch", "commit", "edit"], "missing name or version");
    write(
        p,
        "edit/package.json",
        json!({"name":"foo","version":"1.0.0"}),
    );
    fs::write(p.join("edit/.npm-patch-update.json"), "not json").unwrap();
    run(p, &["patch", "commit", "edit"], "EPATCHBADMARKER");
    assert!(run(p, &["patch", "ls"], "").is_empty());
    fs::remove_file(p.join("package.json")).unwrap();
    assert!(run(p, &["patch", "ls"], "").is_empty());
}
#[test]
fn updates_validate_before_fetch() {
    let d = project(
        json!({"foo@1.0.0":"patches/foo@1.0.0.patch","foo@2.0.0":"patches/foo@2.0.0.patch","bar":"patches/custom.patch","other":"patches/other@1.0.0.patch"}),
    );
    let p = d.path();
    let before = fs::read(p.join("package.json")).unwrap();
    for (spec, code) in [
        ("nope", "EPATCHNOTFOUND"),
        ("foo@9.9.9", "EPATCHNOTFOUND"),
        ("foo", "EPATCHAMBIGUOUS"),
        ("bar", "EPATCHBASE"),
        ("other", "could not read the lockfile"),
    ] {
        run(p, &["patch", "update", spec], code);
    }
    for (v, code) in [
        ("1.0.0", "EPATCHNOOP"),
        ("1.x", "EPATCHBADTO"),
        ("2.0.0", "EPATCHEXISTS"),
    ] {
        run(p, &["patch", "update", "foo@1.0.0", "--to", v], code);
    }
    assert_eq!(before, fs::read(p.join("package.json")).unwrap());
    assert!(!p.join("patches").exists());
}
#[test]
fn patch_completion() {
    let d = project(json!({}));
    for (args, expected) in [
        (vec!["mod", "patch"], "add\ncommit\nupdate\nls\nrm\n"),
        (vec!["mod", "patch", "add", "x"], ""),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .env("COMP_CWORD", args.len().to_string())
            .args(["completion", "--"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
    }
}
#[test]
fn selector_counts() {
    let d = project(
        json!({"foo@1.0.0":"patches/exact.patch","foo@>=2.0.0 <4.0.0":"patches/a.patch","foo@>=3.0.0 <5.0.0":"patches/b.patch"}),
    );
    let p = d.path();
    write(
        p,
        "node_modules/foo/package.json",
        json!({"name":"foo","version":"1.0.0"}),
    );
    write(
        p,
        "node_modules/b/package.json",
        json!({"name":"b","version":"1.0.0","dependencies":{"foo":"3.5.0"}}),
    );
    write(
        p,
        "node_modules/b/node_modules/foo/package.json",
        json!({"name":"foo","version":"3.5.0"}),
    );
    let out = run(p, &["patch", "ls"], "");
    assert_eq!(
        out,
        "patches/exact.patch\tfoo@1.0.0\t(1 node)\npatches/a.patch\tfoo@>=2.0.0 <4.0.0\t(error: ambiguous selectors)\npatches/b.patch\tfoo@>=3.0.0 <5.0.0\t(error: ambiguous selectors)\n"
    );
    for (key, count) in [("foo", "2 nodes"), ("foo@^1", "1 node")] {
        write(
            p,
            "package.json",
            json!({"name":"root","patchedDependencies":{(key):"a.patch"}}),
        );
        assert_eq!(
            run(p, &["patch", "ls"], ""),
            format!("a.patch\t{key}\t({count})\n")
        );
    }
    run(p, &["patch", "add", "foo"], "EPATCHAMBIGUOUS");
    run(p, &["patch", "add", "foo@>=1"], "EPATCHAMBIGUOUS");
}
#[test]
fn unused_patch_flag_is_cli_only() {
    for (flag, rc) in [(false, false), (true, false), (false, true)] {
        let d = project(json!({"ghost@1.0.0":"patches/ghost.patch"}));
        let p = d.path();
        fs::create_dir(p.join("patches")).unwrap();
        fs::write(p.join("patches/ghost.patch"), "--- a/x\n+++ b/x\n").unwrap();
        if rc {
            fs::write(p.join(".npmrc"), "allow-unused-patches=true\n").unwrap();
        }
        let mut args = vec!["install", "--ignore-scripts", "--no-audit"];
        if flag {
            args.push("--allow-unused-patches");
        }
        run(p, &args, if flag { "" } else { "EPATCHUNUSED" });
    }
}
#[test]
fn remove_outside() {
    let d = project(json!({"foo":"../outside.patch"}));
    run(d.path(), &["patch", "rm", "foo"], "EPATCHUNSAFE");
}

fn fixture(next: &str, selector: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let pkg = json!({"name":"root","version":"1.0.0","dependencies":{"foo":"1.0.0","other":"1.0.0"},"patchedDependencies":{(selector):"patches/foo@1.0.0.patch"}});
    write(p, "package.json", pkg.clone());
    let mut packages = json!({"":pkg,"node_modules/other":{"version":"1.0.0","dependencies":{"foo":"2.0.0"},"resolved":"https://registry.npmjs.org/other/-/other-1.0.0.tgz"}});
    for (version, text, loc) in [
        ("1.0.0", "a\nb\nc\n", "node_modules/foo"),
        ("2.0.0", next, "node_modules/other/node_modules/foo"),
    ] {
        write(
            p,
            "source/package.json",
            json!({"name":"foo","version":version}),
        );
        fs::write(p.join("source/index.js"), text).unwrap();
        let file = run(p, &["pack", "./source", "--ignore-scripts"], "");
        let blob = fs::read(p.join(file.trim())).unwrap();
        let sri = modpkg_ssri::from_data(&blob, "sha512").unwrap().to_string();
        modpkg_cacache::write(
            &p.join("cache/_cacache"),
            &modpkg_ssri::Integrity::parse(&sri).unwrap(),
            &blob,
        )
        .unwrap();
        packages[loc] = json!({"version":version,"resolved":format!("https://registry.npmjs.org/foo/-/foo-{version}.tgz"),"integrity":sri});
    }
    write(
        p,
        "package-lock.json",
        json!({"name":"root","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":packages}),
    );
    fs::create_dir(p.join("patches")).unwrap();
    fs::write(
        p.join("patches/foo@1.0.0.patch"),
        "--- a/index.js\n+++ b/index.js\n@@ -1,3 +1,3 @@\n-a\n+AA\n b\n c\n",
    )
    .unwrap();
    fs::create_dir_all(p.join("node_modules/foo")).unwrap();
    fs::write(p.join("node_modules/foo/index.js"), "keep dirty").unwrap();
    d
}
fn verify_rebased(p: &Path) {
    let pkg: Value = serde_json::from_slice(&fs::read(p.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        pkg["patchedDependencies"],
        json!({"foo@2.0.0":"patches/foo@2.0.0.patch"})
    );
    assert!(!p.join("patches/foo@1.0.0.patch").exists());
    let diff = fs::read_to_string(p.join("patches/foo@2.0.0.patch")).unwrap();
    assert!(
        diff.contains("+AA") && !diff.contains(".npm-patch-update"),
        "{diff}"
    );
    assert_eq!(
        fs::read_to_string(p.join("node_modules/foo/index.js")).unwrap(),
        "keep dirty"
    );
    let lock: Value =
        serde_json::from_slice(&fs::read(p.join("package-lock.json")).unwrap()).unwrap();
    assert_eq!(
        lock["packages"]["node_modules/other/node_modules/foo"]["patched"]["path"],
        "patches/foo@2.0.0.patch"
    );
}
#[test]
fn exact_update() {
    for flag in ["--ignore-scripts", "--strict-allow-scripts"] {
        let d = fixture("a\nb\nCC\n", "foo@1.0.0");
        let p = d.path();
        run(p, &["patch", "update", "foo"], "EPATCHNOOP");
        let out = run(p, &["patch", "update", "foo", "--to=2.0.0", flag], "");
        assert!(out.contains("Updated foo@1.0.0 -> foo@2.0.0"));
        verify_rebased(p);
        let diff = fs::read_to_string(p.join("patches/foo@2.0.0.patch")).unwrap();
        assert!(diff.contains(" CC"), "{diff}");
    }
}
#[test]
fn conflict_and_noop_retry() {
    let d = fixture("new\nb\nc\n", "foo@1.0.0");
    let p = d.path();
    let before = fs::read(p.join("package.json")).unwrap();
    let out = run(
        p,
        &[
            "patch",
            "update",
            "foo",
            "--to",
            "2.0.0",
            "--edit-dir",
            "edit",
        ],
        "",
    );
    assert!(out.contains("Resolve the conflicts"), "{out}");
    assert_eq!(before, fs::read(p.join("package.json")).unwrap());
    let path = p.join("edit/index.js");
    assert!(fs::read_to_string(&path).unwrap().contains("<<<<<<<"));
    fs::write(&path, "new\nb\nc\n").unwrap();
    run(p, &["patch", "commit", "edit"], "");
    assert!(p.join("edit/.npm-patch-update.json").exists());
    assert_eq!(before, fs::read(p.join("package.json")).unwrap());
    fs::write(&path, "AA\nb\nc\n").unwrap();
    run(p, &["patch", "commit", "edit"], "");
    verify_rebased(p);
}
#[test]
fn stale_or_empty_patch() {
    let d = fixture("AA\nb\nc\n", "foo@1.0.0");
    let p = d.path();
    run(p, &["patch", "update", "foo", "--to=2.0.0"], "EPATCHEMPTY");
    fs::write(p.join("patches/foo@1.0.0.patch"), "invalid").unwrap();
    run(p, &["patch", "update", "foo", "--to=2.0.0"], "EPATCHBASE");
    let d = fixture("new\n", "foo@^5");
    run(
        d.path(),
        &["patch", "update", "foo"],
        "no installed version matches the patch selector",
    );
}

#[test]
fn matching_range_and_name_only() {
    let d = fixture("a\nb\nCC\n", "foo@^2");
    run(d.path(), &["patch", "update", "foo"], "");
    verify_rebased(d.path());
    let d = fixture("a\nb\nCC\n", "foo");
    let p = d.path();
    run(
        p,
        &[
            "patch",
            "update",
            "foo",
            "--to=2.0.0",
            "--patches-dir=../outside",
        ],
        "EPATCHUNSAFE",
    );
    run(p, &["patch", "update", "foo"], "");
    let pkg: Value = serde_json::from_slice(&fs::read(p.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        pkg["patchedDependencies"],
        json!({"foo":"patches/foo@1.0.0.patch","foo@2.0.0":"patches/foo@2.0.0.patch"})
    );
    assert!(p.join("patches/foo@1.0.0.patch").is_file());
}

#[test]
fn name_only_conflict_forks() {
    let d = fixture("new\nb\nc\n", "foo");
    let p = d.path();
    run(
        p,
        &["patch", "update", "foo", "--to=2.0.0", "--edit-dir=edit"],
        "",
    );
    let marker: Value =
        serde_json::from_slice(&fs::read(p.join("edit/.npm-patch-update.json")).unwrap()).unwrap();
    assert_eq!(marker, json!({"name":"foo","removeKey":null}));
    fs::write(p.join("edit/index.js"), "AA\nb\nc\n").unwrap();
    run(p, &["patch", "commit", "edit"], "");
    let pkg: Value = serde_json::from_slice(&fs::read(p.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        pkg["patchedDependencies"],
        json!({"foo":"patches/foo@1.0.0.patch","foo@2.0.0":"patches/foo@2.0.0.patch"})
    );
}

#[test]
fn non_registry_install() {
    let d = project(json!({}));
    let p = d.path();
    write(
        p,
        "package.json",
        json!({"name":"root","dependencies":{"foo":"file:./local"}}),
    );
    write(
        p,
        "node_modules/foo/package.json",
        json!({"name":"foo","version":"1.0.0"}),
    );
    run(p, &["patch", "add", "foo"], "EPATCHNONREGISTRY");
    write(
        p,
        "node_modules/other/package.json",
        json!({"name":"other","version":"1.0.0","dependencies":{"foo":"^1"}}),
    );
    write(
        p,
        "node_modules/other/node_modules/foo/package.json",
        json!({"name":"foo","version":"1.0.0"}),
    );
    run(p, &["patch", "add", "foo@1.0.0"], "EPATCHNONREGISTRY");
}
