//! Read and repair only an isolated cache fixture.
use std::{fs, process::Command};
#[test]
fn cache_verify() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path().join("fixture");
    let content = cache.join("_cacache/content-v2/sha256/ba/78");
    fs::create_dir_all(&content).unwrap();
    let path = content.join("16bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    fs::write(&path, b"abc").unwrap();
    // npm/cli 7acc3775 test/lib/commands/cache.js "cache verify" and
    // "cache verify w/ extra output" use standard output even with --json.
    let run = |flags: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .env("HOME", d.path())
            .env("USERPROFILE", d.path())
            .env("PREFIX", d.path())
            .args(["cache", "verify", "--cache"])
            .arg(&cache)
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let output = String::from_utf8(out.stdout).unwrap();
        let mut lines = output.lines();
        let first = lines.next().unwrap();
        assert!(first.starts_with("Cache verified and compressed ("), "{first}");
        let elapsed = lines.next_back().unwrap();
        assert!(elapsed.starts_with("Finished in ") && elapsed.ends_with('s'));
        lines.collect::<Vec<_>>().join("\n")
    };
    for flags in [&["--json"][..], &[]] {
        assert_eq!(run(flags), "Content verified: 1 (3 bytes)\nIndex entries: 0");
        assert_eq!(fs::read(&path).unwrap().as_slice(), b"abc");
    }
    fs::write(&path, b"bad").unwrap();
    assert_eq!(
        run(&["--json", "--silent"]),
        "Content verified: 0 (0 bytes)\nCorrupted content removed: 1\n\
         Content garbage-collected: 1 (3 bytes)\nIndex entries: 0"
    );
    assert!(!path.exists());
}

#[test]
fn npm_index_replay_and_explicit_add() {
    use modpkg_cacache::{
        entry_index::{HTTP_KEY, bucket_path},
        write,
    };
    use modpkg_ssri::{Integrity, from_data};
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let cache = d.join("cache/_cacache");
    let base = "https://registry.example.invalid";
    let url = format!("{base}/example");
    let key = format!("{HTTP_KEY}{url}");
    let tarball = format!("{base}/example/-/example-1.0.0.tgz");
    let tar_integrity = from_data(b"abc", "sha512").unwrap().to_string();
    let data=json!({"name":"example","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":"example","version":"1.0.0","dist":{"tarball":tarball,"integrity":tar_integrity}}}}).to_string();
    let sri = from_data(data.as_bytes(), "sha512").unwrap().to_string();
    let entry=json!({"key":key,"size":data.len(),"integrity":sri,"metadata":{"url":url,"reqHeaders":{},"resHeaders":{}}}).to_string();
    let hash = from_data(entry.as_bytes(), "sha1").unwrap().hex_digest();
    let path = bucket_path(&cache, &key).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let raw = format!("\n{hash}\t{entry}");
    fs::write(&path, &raw).unwrap();
    write(&cache, &Integrity::parse(&sri).unwrap(), data.as_bytes()).unwrap();
    write(&cache, &Integrity::parse(&tar_integrity).unwrap(), b"abc").unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("npm_config_")
            {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .current_dir(d)
            .env("HOME", d)
            .env("PREFIX", d)
            .args(args)
            .args(["--offline", "--registry", base, "--cache"])
            .arg(d.join("cache"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(run(&["view", "example", "version"]), "1.0.0\n");
    assert_eq!(run(&["cache", "add", "example"]), "");
    assert_eq!(
        run(&["cache", "ls", "example@^1"]),
        format!("{key}\n{HTTP_KEY}{tarball}\n")
    );
    assert_eq!(run(&["cache", "ls", "example@^2"]), format!("{key}\n"));
    assert_eq!(run(&["cache", "ls", "other"]), "");
    for spec in ["example@npm:other@1", "example@file:./pkg.tgz"] {
        assert_eq!(run(&["cache", "ls", spec]), format!("{key}\n"));
    }
    for spec in ["./pkg.tgz", "file:./dir", "https://example.org/pkg.tgz"] {
        assert_eq!(run(&["cache", "ls", spec]), "");
    }
    assert_eq!(fs::read_to_string(path).unwrap(), raw);
}

// npm/cli 7acc3775 test/lib/commands/cache.js "cache verify" and "cache ls"
// run after the devEngines check. Configured force cannot approve deletion.
#[test]
fn cache_checks_engines_before_inspection_and_keeps_clean_opt_in_explicit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("fixture");
    let store = cache.join("_cacache");
    fs::create_dir_all(store.join("index-v5")).unwrap();
    let marker = store.join("marker");
    fs::write(&marker, b"keep").unwrap();
    let pkg = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_force")
            .env_remove("NPM_CONFIG_FORCE")
            .args(["cache", "--cache"])
            .arg(&cache)
            .args(args)
            .output()
            .unwrap()
    };
    for action in ["ls", "verify"] {
        let out = run(&[action]);
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("code EBADDEVENGINES"));
    }
    let out = run(&["ls", "--force"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("warn EBADDEVENGINES"));
    fs::write(root.join(".npmrc"), "force=true\n").unwrap();
    let out = run(&["clean"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("rerun this command with --force"));
    assert_eq!(fs::read_to_string(marker).unwrap(), "keep");
}

// npm/cli 7acc3775 test/lib/commands/cache.js "cache ls pkgs" and
// "cache add single pkg": npa and pacote both propagate package argument codes.
#[test]
fn malformed_cache_requests_keep_their_package_argument_codes() {
    let tmp = tempfile::tempdir().unwrap();
    for action in ["ls", "add"] {
        for (spec, code) in [
            ("demo@bad tag", "EINVALIDTAGNAME"),
            ("bad?@1", "EINVALIDPACKAGENAME"),
            ("demo@unknown://pkg", "EUNSUPPORTEDPROTOCOL"),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(tmp.path())
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .env("npm_config_cache", tmp.path().join("cache"))
                .args(["cache", action, "--offline", "--json", "--silent", spec])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{action} {spec}: {out:?}");
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], code, "{action} {spec}: {report}");
        }
    }
}

// npm/cli@7acc3775 cache.js "add" usage failure. Cache listings use
// standard output, but errors still honor the effective JSON setting.
#[test]
fn cache_add_usage_honors_project_json_and_cli_negation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(root.join(".npmrc"), "json=true\n").unwrap();
    for json in [true, false] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .env_remove("NPM_CONFIG_JSON")
            .env_remove("NPM_CONFIG_LOGLEVEL")
            .env_remove("npm_config_json")
            .args(["cache", "add", "--silent", "--offline"]);
        if !json {
            cmd.arg("--json=false");
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        if json {
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], "EUSAGE");
            let summary = report["error"]["summary"].as_str().unwrap();
            assert!(summary.contains("First argument to `add` is required"));
        } else {
            assert!(out.stdout.is_empty(), "{out:?}");
        }
    }
}

fn inspect_npx(root: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["cache", "npx"])
        .args(args)
        .args(["--offline", "--no-color", "--cache"])
        .arg(root.join("fixture"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}

// npm/cli 7acc3775 test/lib/commands/cache.js "cache npx ls: some entries"
// and "cache npx info: valid entry with _npx directory package".
#[test]
fn npx_inspection_decodes_manifest_and_lock_as_utf8_without_rewriting_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("fixture");
    let entry = cache.join("_npx/abcd");
    fs::create_dir_all(&entry).unwrap();
    let pkg = b"\xef\xbb\xbf{\"name\":\"app\",\"_npx\":{\"packages\":[\"./local-\xff\"]}}";
    let lock = b"{\"lockfileVersion\":3,\"packages\":{\"\":{\"description\":\"\xff\"}}}";
    fs::write(entry.join("package.json"), pkg).unwrap();
    fs::write(entry.join("package-lock.json"), lock).unwrap();
    let inspect = |args: &[&str]| inspect_npx(root, args);
    assert_eq!(inspect(&["ls"]), "abcd: ./local-\u{fffd}\n");
    let info = inspect(&["info", "ab"]);
    let title = "valid npx cache entry with key abcd\n";
    assert!(info.starts_with(title), "{info}");
    let details = "packages:\n- ./local-\u{fffd}\n\n";
    assert!(info.ends_with(details), "{info}");
    let read = |name: &str| fs::read(entry.join(name)).unwrap();
    assert_eq!(read("package.json"), pkg.as_slice());
    assert_eq!(read("package-lock.json"), lock.as_slice());
}

// npm/cli 7acc3775 cache.js npxInfo loads a virtual tree. Arborist's
// load-virtual.js requires the package-lock.json read by shrinkwrap.js.
#[test]
fn npx_info_requires_the_public_lock_even_when_a_legacy_shrinkwrap_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let entry = root.join("fixture/_npx/abcd");
    fs::create_dir_all(&entry).unwrap();
    fs::write(entry.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let legacy = entry.join("npm-shrinkwrap.json");
    let lock = r#"{"lockfileVersion":3,"packages":{"":{"name":"app"}}}"#;
    fs::write(&legacy, lock).unwrap();
    let inspect = || inspect_npx(root, &["info", "abcd"]);
    assert!(inspect().starts_with("invalid npx cache entry with key abcd"));
    fs::write(entry.join("package-lock.json"), lock).unwrap();
    fs::write(&legacy, r#"{"lockfileVersion":99}"#).unwrap();
    assert!(inspect().starts_with("valid npx cache entry with key abcd"));
    assert_eq!(fs::read_to_string(legacy).unwrap(), r#"{"lockfileVersion":99}"#);
}
