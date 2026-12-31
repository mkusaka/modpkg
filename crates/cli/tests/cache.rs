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
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .env("HOME", d.path())
            .env("PREFIX", d.path())
            .args(["cache", "verify", "--cache"])
            .arg(&cache)
            .arg("--json")
            .output()
            .unwrap()
    };
    let shown = std::path::Path::new("~").join("fixture").join("_cacache");
    let header = format!("Cache verified and compressed ({})", shown.display());
    let report = |expected: &[&str]| {
        let out = run();
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let text = std::str::from_utf8(&out.stdout).unwrap();
        let mut lines = text.lines().collect::<Vec<_>>();
        let elapsed = lines
            .pop()
            .unwrap()
            .strip_prefix("Finished in ")
            .unwrap()
            .strip_suffix('s')
            .unwrap()
            .parse::<f64>()
            .unwrap();
        assert!(elapsed.is_finite() && elapsed >= 0.0);
        assert_eq!(lines, expected);
    };
    report(&[&header, "Content verified: 1 (3 bytes)", "Index entries: 0"]);
    assert!(path.is_file());
    fs::write(&path, b"bad").unwrap();
    report(&[
        &header,
        "Content verified: 0 (0 bytes)",
        "Corrupted content removed: 1",
        "Content garbage-collected: 1 (3 bytes)",
        "Index entries: 0",
    ]);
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
