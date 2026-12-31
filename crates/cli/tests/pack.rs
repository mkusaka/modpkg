//! Local and registry scenarios from npm/cli test/lib/commands/pack.js.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

fn run(cwd: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .arg("pack")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn dry_run_and_pack_destination() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"test-package","version":"1.0.0"}"#,
    )
    .unwrap();
    let filename = "test-package-1.0.0.tgz";
    for allow in ["none", "root"] {
        let args = ["--dry-run=true", "--allow-directory", allow];
        assert_eq!(run(cwd, &args, true).trim(), filename);
        assert!(!cwd.join(filename).exists());
    }
    assert_eq!(run(cwd, &["--dry-run"], true).trim(), filename);
    assert!(!cwd.join(filename).exists());
    let destination = cwd.join("tar-destination");
    fs::create_dir(&destination).unwrap();
    assert_eq!(
        run(cwd, &["--pack-destination", "tar-destination"], true).trim(),
        filename
    );
    assert!(destination.join(filename).is_file());
    fs::remove_file(destination.join(filename)).unwrap();
    assert_eq!(run(cwd, &[], true).trim(), filename);
    assert!(cwd.join(filename).is_file());
}

#[test]
fn scoped_manifest_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::create_dir(cwd.join("lib")).unwrap();
    let manifest = json!({"name":"@npm/test-package","version":"1.0.0","files":["lib"],"bin":"cli.js","patchedDependencies":{"a":"lib/a.patch"}});
    fs::write(cwd.join("package.json"), manifest.to_string()).unwrap();
    for path in [
        "README.md",
        "lib/a.js",
        "lib/a.patch",
        "cli.js",
        "private.txt",
        ".npmrc",
        "lib/.npmrc",
        "package-lock.json",
    ] {
        fs::write(cwd.join(path), "test").unwrap();
    }
    let output: Value = serde_json::from_str(&run(cwd, &["--json"], true)).unwrap();
    let info = &output["@npm/test-package"];
    assert_eq!(info["filename"], "npm-test-package-1.0.0.tgz");
    let bytes = fs::read(cwd.join("npm-test-package-1.0.0.tgz")).unwrap();
    assert_eq!(info["size"], bytes.len());
    assert!(info["integrity"].as_str().unwrap().starts_with("sha512-"));
    let files = info["files"].as_array().unwrap();
    assert_eq!(
        files
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["README.md", "cli.js", "lib/a.js", "package.json"]
    );
    assert_eq!(files[1]["mode"], 0o755);
    assert_eq!(
        fs::read_to_string(cwd.join("package.json")).unwrap(),
        manifest.to_string()
    );
}

#[test]
fn invalid_manifests_and_failing_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(cwd.join("package.json"), "{}").unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_mod"))
        .arg("pack")
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&invalid.stderr)
            .contains("Invalid package, must have name and version"),
        "{invalid:?}"
    );
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"prepack":"exit 9"}}"#,
    )
    .unwrap();
    run(cwd, &[], false);
    assert!(!cwd.join("a-1.0.0.tgz").exists());
    run(cwd, &["--ignore-scripts"], true);
    assert!(cwd.join("a-1.0.0.tgz").exists());
}

#[test]
fn scoped_bundle_and_global_ignore() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"),r#"{"name":"demo","version":"1.0.0","bundleDependencies":true,"dependencies":{"@test/pkg":"*"},"devDependencies":{"dev":"*"}}"#).unwrap();
    fs::create_dir_all(root.join("node_modules/@test/pkg")).unwrap();
    fs::write(
        root.join("node_modules/@test/pkg/package.json"),
        r#"{"name":"@test/pkg","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("node_modules/dev")).unwrap();
    fs::write(
        root.join("node_modules/dev/package.json"),
        r#"{"name":"dev","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join("ignore"), "ignored.txt\nignore\n").unwrap();
    fs::write(root.join("ignored.txt"), "secret").unwrap();
    let out: Value = serde_json::from_str(&run(
        root,
        &["--global-ignore-file", "ignore", "--dry-run", "--json"],
        true,
    ))
    .unwrap();
    assert_eq!(out["demo"]["bundled"], json!(["@test/pkg"]));
    assert_eq!(out["demo"]["entryCount"], 2);
}

#[test]
fn local_tarball_reuses_original_bytes_without_executing_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","scripts":{"prepack":"exit 9"}}"#,
    )
    .unwrap();
    let before: Value =
        serde_json::from_str(&run(root, &["--ignore-scripts", "--json"], true)).unwrap();
    let original = root.join("demo-1.0.0.tgz");
    let input = root.join("input.tgz");
    fs::rename(&original, &input).unwrap();
    let after: Value =
        serde_json::from_str(&run(root, &["file:input.tgz", "--dry-run", "--json"], true)).unwrap();
    assert_eq!(before, after);
    assert!(!original.exists());
    run(root, &["./input.tgz"], true);
    assert_eq!(fs::read(&input).unwrap(), fs::read(&original).unwrap());
    fs::write(input, "bad tarball").unwrap();
    run(root, &["./input.tgz"], false);
}

#[test]
fn registry_package_must_match_both_integrity_and_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    run(root, &[], true);
    let filename = root.join("demo-1.0.0.tgz");
    let data = fs::read(&filename).unwrap();
    fs::remove_file(&filename).unwrap();
    for (name, bad_digest) in [("demo", true), ("wrong", false), ("demo", false)] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let hash = modpkg_ssri::from_data(if bad_digest { b"corrupt" } else { &data }, "sha512")
            .unwrap()
            .to_string();
        let meta = json!({"name":name,"dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":name,"version":"1.0.0","dist":{"tarball":format!("{base}/pkg.tgz"),"integrity":hash}}}});
        let bytes = data.clone();
        let worker = serve(
            server,
            vec![
                (format!("/{name}"), meta.to_string().into_bytes()),
                ("/pkg.tgz".to_owned(), bytes),
            ],
        );

        let ok = name == "demo" && !bad_digest;
        let cache = format!("cache-{name}-{bad_digest}");
        run(
            root,
            &[
                name,
                "--registry",
                &base,
                "--cache",
                &cache,
                "--fetch-retries=0",
            ],
            ok,
        );
        worker.join().unwrap();
        assert_eq!(filename.exists(), ok);
        if ok {
            assert_eq!(fs::read(&filename).unwrap(), data);
            run(
                root,
                &[
                    "demo@1.0.0",
                    "--offline",
                    "--registry",
                    &base,
                    "--cache",
                    &cache,
                    "--dry-run",
                ],
                true,
            );
        }
    }
}

// npm 12.2.3 treats a tarball passed to pack as a non-root file fetch.
#[test]
fn pack_respects_file_policy_for_local_archives() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"leaf","version":"1.0.0"}"#,
    )
    .unwrap();
    run(cwd, &["--ignore-scripts"], true);
    for flags in [&["--allow-file", "none"][..], &["--allow-file=root"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(cwd)
            .args(["pack", "--offline", "--dry-run"])
            .args(flags)
            .arg("./leaf-1.0.0.tgz")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("EALLOWFILE"),
            "{out:?}"
        );
    }
    assert_eq!(
        run(
            cwd,
            &["--allow-file", "all", "--dry-run", "./leaf-1.0.0.tgz"],
            true
        )
        .trim(),
        "leaf-1.0.0.tgz"
    );
}

fn serve(server: TcpListener, requests: Vec<(String, Vec<u8>)>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for (path, body) in requests {
            let deadline = Instant::now() + Duration::from_secs(5);
            let stream = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(Instant::now() < deadline, "missing GET {path}");
                thread::sleep(Duration::from_millis(5))
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0)
            }
            assert!(
                head.to_ascii_lowercase()
                    .starts_with(&format!("get {path} ").to_ascii_lowercase()),
                "{head}"
            );
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            reader.get_mut().write_all(&body).unwrap();
        }
    })
}

// npm/cli test/lib/commands/pack.js:185,217
#[test]
fn pack_release_age_uses_target_scope() {
    for (name, spec, allowed) in [
        ("@myscope/some-package", "@myscope/some-package@1.2.3", true),
        (
            "other-package",
            "@myscope/alias@npm:other-package@1.2.3",
            false,
        ),
        (
            "@myscope/some-package",
            "alias@npm:@myscope/some-package@1.2.3",
            true,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            json!({"name":name,"version":"1.2.3"}).to_string(),
        )
        .unwrap();
        let filename = run(root, &[], true).trim().to_owned();
        let path = root.join(&filename);
        let data = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let hash = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
        let meta = json!({"name":name,"dist-tags":{"latest":"1.2.3"},"time":{"1.2.3":"2099-01-01T00:00:00Z"},"versions":{"1.2.3":{"name":name,"version":"1.2.3","dist":{"tarball":format!("{base}/pkg.tgz"),"integrity":hash}}}});
        let mut replies = vec![(
            format!("/{}", name.replace('/', "%2f")),
            meta.to_string().into_bytes(),
        )];
        if allowed {
            replies.push(("/pkg.tgz".into(), data.clone()));
        }
        let worker = serve(server, replies);
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([
                "pack",
                spec,
                "--registry",
                &base,
                "--cache",
                "cache",
                "--min-release-age",
                "7",
                "--min-release-age-exclude",
                if spec.starts_with("alias@") {
                    "first, @myscope/*"
                } else {
                    "@myscope/*"
                },
                "--fetch-retries=0",
            ])
            .output()
            .unwrap();
        worker.join().unwrap();
        assert_eq!(out.status.success(), allowed, "{out:?}");
        if allowed {
            assert_eq!(
                String::from_utf8(out.stdout).unwrap().trim(),
                "myscope-some-package-1.2.3.tgz"
            );
            assert_eq!(fs::read(path).unwrap(), data);
        } else {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("ETARGET"),
                "{out:?}"
            );
            assert!(!path.exists());
        }
    }
}

#[test]
fn scoped_filename() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"@npm/test-package","version":"1.0.0"}"#,
    )
    .unwrap();
    let filename = "npm-test-package-1.0.0.tgz";
    assert_eq!(run(cwd, &[], true).trim(), filename);
    assert!(cwd.join(filename).is_file());
}

#[test]
fn json_report() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let manifest = r#"{"name":"test-package","version":"1.0.0"}"#;
    fs::write(cwd.join("package.json"), manifest).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(["pack", "--json"])
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    let report = &data["test-package"];
    let filename = "test-package-1.0.0.tgz";
    assert_eq!(report["filename"], filename);
    assert_eq!(report["id"], "test-package@1.0.0");
    assert_eq!(report["unpackedSize"], manifest.len());
    assert_eq!(report["entryCount"], 1);
    assert_eq!(report["files"][0]["path"], "package.json");
    assert_eq!(
        report["size"],
        fs::metadata(cwd.join(filename)).unwrap().len()
    );
}

#[test]
fn pack_foreground_scripts() {
    for flag in [
        None,
        Some("--foreground-scripts=false"),
        Some("--no-foreground-scripts"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let manifest = r#"{"name":"test-fg-scripts","version":"0.0.0","scripts":{"prepack":"echo prepack!","postpack":"echo postpack!"}}"#;
        fs::write(cwd.join("package.json"), manifest).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(["pack", "--dry-run", "--no-unicode"])
            .args(flag)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        let notices: Vec<_> = stderr
            .lines()
            .filter_map(|line| line.strip_prefix("mod notice run "))
            .collect();
        if flag.is_none() {
            assert_eq!(
                notices,
                [
                    "test-fg-scripts@0.0.0 prepack",
                    "echo prepack!",
                    "test-fg-scripts@0.0.0 postpack",
                    "echo postpack!"
                ]
            );
        } else {
            assert!(notices.is_empty());
        }
        let filename = "test-fg-scripts-0.0.0.tgz";
        assert_eq!(stdout.lines().last(), Some(filename));
        if flag.is_some() {
            assert_eq!(stdout.trim(), filename);
        } else {
            assert!(
                stdout.contains("prepack!") && stdout.contains("postpack!"),
                "{stdout}"
            );
        }
        for notice in [
            "package: test-fg-scripts@0.0.0",
            "Tarball Contents",
            "110B package.json",
            "Tarball Details",
            "unpacked size: 110 B",
            "integrity: sha512-",
            "total files: 1",
        ] {
            assert!(stderr.contains(notice), "{stderr}");
        }
        assert!(!cwd.join(filename).exists());
    }
}

#[test]
fn explicit_workspace_root() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"workspaces-test","version":"1.0.0","workspaces":["child"]}"#,
    )
    .unwrap();
    fs::create_dir(cwd.join("child")).unwrap();
    fs::write(
        cwd.join("child/package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
    assert_eq!(
        run(cwd, &["--workspaces", cwd.to_str().unwrap()], true).trim(),
        "workspaces-test-1.0.0.tgz"
    );
    assert!(!cwd.join("child-1.0.0.tgz").exists());

    // Pack.execWorkspaces warns with one argument when the user names
    // a package instead of asking for the selected workspace set.
    // npm/cli 7acc3775 accepts the same color option before the command.
    for (before, after) in [
        (&["--color", "always"][..], &[][..]),
        (&[][..], &["--color=always"][..]),
        (&["--no-color", "always"][..], &[][..]),
        (&[][..], &["--no-color=always"][..]),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(cwd)
            .args(before)
            .args(["pack", "--workspaces", "--dry-run", "--ignore-scripts"])
            .args(after)
            .args(["--loglevel=warn", "./child"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let title = "\x1b[94mIgnoring workspaces for specified package(s)\x1b[39m";
        assert!(err.contains(title), "{err}");
    }
    assert!(!cwd.join("child-1.0.0.tgz").exists());
}

// npm/cli test/lib/utils/tar.js
fn contents_report(blob: &[u8], files: Value, bundled: Value, unpacked: usize) {
    let info = modpkg_libnpmpack::inspect(blob).unwrap();
    assert_eq!(
        info,
        json!({"id":"my-cool-pkg@1.0.0","name":"my-cool-pkg","version":"1.0.0","size":blob.len(),"unpackedSize":unpacked,"shasum":modpkg_ssri::from_data(blob,"sha1").unwrap().hex_digest(),"integrity":modpkg_ssri::from_data(blob,"sha512").unwrap().to_string(),"filename":"my-cool-pkg-1.0.0.tgz","entryCount":files.as_array().unwrap().len(),"files":files,"bundled":bundled})
    );
}
#[test]
fn only_package_json() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        serde_json::to_string_pretty(&json!({"name":"my-cool-pkg","version":"1.0.0"})).unwrap(),
    )
    .unwrap();
    let name = run(cwd, &[], true);
    contents_report(
        &fs::read(cwd.join(name.trim())).unwrap(),
        json!([{"path":"package.json","size":49,"mode":420}]),
        json!([]),
        49,
    );
}
#[test]
fn explicit_directories() {
    contents_report(
        include_bytes!("fixtures/explicit-directories.tgz"),
        json!([
        {"path":"","size":0,"mode":493},
        {"path":"node_modules/","size":0,"mode":493},
        {"path":"node_modules/bundle-dep/","size":0,"mode":493},
        {"path":"node_modules/bundle-dep/package.json","size":48,"mode":420},
        {"path":"package.json","size":49,"mode":420}
        ]),
        json!(["bundle-dep"]),
        97,
    );
}
#[test]
fn unicode_notice() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(["pack", "--dry-run", "--unicode"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("📦  demo@1.0.0")
    );
}

#[test]
fn tar_notices_with_bundle() {
    for name in ["my-cool-pkg", "@myscope/my-cool-pkg"] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let manifest=json!({"name":name,"version":"1.0.0","bundleDependencies":["bundle-dep"],"dependencies":{"bundle-dep":"1.0.0"}}).to_string();
        fs::write(cwd.join("package.json"), &manifest).unwrap();
        for (path, body) in [("cat", "meow"), ("chai", "blub"), ("dog", "woof")] {
            fs::write(cwd.join(path), body).unwrap();
        }
        fs::create_dir_all(cwd.join("node_modules/bundle-dep")).unwrap();
        fs::write(cwd.join("node_modules/bundle-dep/package.json"), "").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(["pack", "--dry-run", "--no-unicode"])
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let log = String::from_utf8(out.stderr).unwrap();
        let lines = log
            .lines()
            .filter_map(|s| s.strip_prefix("mod notice "))
            .filter(|s| {
                !s.starts_with("package size: ")
                    && !s.starts_with("shasum: ")
                    && !s.starts_with("integrity: ")
            })
            .collect::<Vec<_>>();
        let filename = name.trim_start_matches('@').replace('/', "-");
        assert_eq!(
            lines,
            [
                &format!("package: {name}@1.0.0"),
                "Tarball Contents",
                "4B cat",
                "4B chai",
                "4B dog",
                &format!("{}B package.json", manifest.len()),
                "Bundled Dependencies",
                "bundle-dep",
                "Tarball Details",
                &format!("name: {name}"),
                "version: 1.0.0",
                &format!("filename: {filename}-1.0.0.tgz"),
                &format!("unpacked size: {} B", manifest.len() + 12),
                "bundled deps: 1",
                "bundled files: 0",
                "own files: 5",
                "total files: 5"
            ],
            "{log}"
        );
    }
}

#[test]
fn scoped_json_report() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let manifest = concat!(
        r#"{"name":"@myscope/test-package","version":"1.0.0","#,
        r#""scripts":{"prepack":"echo prepack!"}}"#
    );
    assert_eq!(manifest.len(), 88);
    fs::write(cwd.join("package.json"), manifest).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(["pack", "--json"])
        .env("npm_config_progress", "false")
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let filename = "myscope-test-package-1.0.0.tgz";
    let blob = fs::read(cwd.join(filename)).unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let (hook, document) = stdout.split_once('\n').unwrap();
    assert_eq!(hook.trim_end_matches('\r'), "prepack!");
    let report: Value = serde_json::from_str(document).unwrap();
    let expected = json!({"@myscope/test-package": {
        "id":"@myscope/test-package@1.0.0", "name":"@myscope/test-package",
        "version":"1.0.0", "filename":filename, "size":blob.len(), "unpackedSize":88,
        "shasum":modpkg_ssri::from_data(&blob, "sha1").unwrap().hex_digest(),
        "integrity":modpkg_ssri::from_data(&blob, "sha512").unwrap().to_string(),
        "entryCount":1,"files":[{"mode":420,"path":"package.json","size":88}],"bundled":[]
    }});
    assert_eq!(report, expected);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        stderr.lines().collect::<Vec<_>>(),
        [
            "mod notice run @myscope/test-package@1.0.0 prepack",
            "mod notice run echo prepack!"
        ]
    );
}

#[test]
fn separated_pack_flags_and_destination() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"test-package","version":"1.0.0"}"#,
    )
    .unwrap();
    let destination = cwd.join("dist");
    fs::create_dir(&destination).unwrap();
    for dry in ["true", "false"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(cwd)
            .args(["--pack-destination", "dist", "--dry-run", dry, "pack"])
            .args(["--json", "true", "--ignore-scripts", "true"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let filename = "test-package-1.0.0.tgz";
        assert_eq!(report["test-package"]["filename"], filename);
        assert_eq!(destination.join(filename).exists(), dry == "false");
        assert!(!cwd.join(filename).exists());
    }
}

#[test]
fn reject_unknown_pack_flags_before_creating_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    for args in [
        ["--unknown-cli-demo", "pack"],
        ["pack", "--unknown-cli-demo=nonpublic-value"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(args)
            .args(["--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EUNKNOWNCONFIG");
        assert!(!report.to_string().contains("nonpublic-value"));
        assert!(out.stderr.is_empty());
        assert!(!root.join("demo-1.0.0.tgz").exists());
    }
}

// npm/cli test/lib/commands/pack.js "one workspace" and "foreground-scripts
// defaults to true", combined with @npmcli/config's user-agent substitution.
#[test]
fn prepack_user_agent_follows_workspace_selection() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let child = cwd.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(
        cwd.join("package.json"),
        r#"{"name":"owner","version":"1.0.0","workspaces":["child"]}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        json!({
            "name": "child",
            "version": "1.0.0",
            "scripts": { "prepack": "node probe.cjs" }
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        child.join("probe.cjs"),
        "require('fs').writeFileSync('agent', process.env.npm_config_user_agent)",
    )
    .unwrap();
    for (root, flag, expected) in [
        (cwd, "--workspace=child", "scope/true"),
        (child.as_path(), "--no-workspaces", "scope/false"),
    ] {
        let args = [flag, "--dry-run", "--user-agent", "scope/{workspaces}"];
        run(root, &args, true);
        assert_eq!(fs::read_to_string(child.join("agent")).unwrap(), expected);
        assert!(!root.join("child-1.0.0.tgz").exists());
    }
}

// npm/cli test/lib/base-cmd.js "validateCli errors on unknown file configs
// when strict-npmrc is set", before pack executes any package hooks.
#[test]
fn strict_pack_checks_userconfig_before_prepack() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","scripts":{"prepack":"echo started > marker"}}"#,
    )
    .unwrap();
    let config = root.join("user.conf");
    fs::write(&config, "unknown-cli-demo=nonpublic-value\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["pack", "--strict-npmrc", "true", "--json", "--silent"])
        .arg("--userconfig")
        .arg(&config)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EUNKNOWNCONFIG");
    assert!(!report.to_string().contains("nonpublic-value"));
    assert!(out.stderr.is_empty());
    assert!(!root.join("marker").exists());
    assert!(!root.join("demo-1.0.0.tgz").exists());
}

// npm/cli 7acc3775 pack.js exec and test/lib/commands/pack.js "invalid
// packument": a bad second spec fails before packing the first directory.
#[test]
fn pack_reports_argument_codes_before_any_prepack_or_archive_write() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app","version":"1.0.0","scripts":{"prepack":"echo ran > marker"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for (spec, code) in [
        ("demo@bad tag", "EINVALIDTAGNAME"),
        ("bad?@1", "EINVALIDPACKAGENAME"),
        ("demo@unknown://pkg", "EUNSUPPORTEDPROTOCOL"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .env("npm_config_cache", root.join("cache"))
            .args(["pack", "--json", ".", spec])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{spec}: {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], code, "{spec}: {report}");
        assert!(!root.join("marker").exists());
        assert!(!root.join("app-1.0.0.tgz").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/pack.js "foreground-scripts defaults
// to true" and libnpmpack's prepack options after script-shell flattening.
#[test]
fn pack_shell_resets_override_the_project_before_prepack() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app","version":"1.0.0","scripts":{"prepack":"node hook.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join(".npmrc"), "script-shell=missing-shell-for-pack\n").unwrap();
    fs::write(
        root.join("hook.cjs"),
        "console.log(JSON.stringify([process.env.npm_config_script_shell]))",
    )
    .unwrap();
    for flag in [
        "--no-script-shell",
        "--script-shell=false",
        "--script-shell=null",
        "--script-shell=",
    ] {
        let text = run(root, &["--dry-run", "--silent", flag], true);
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines, [r#"[""]"#, "app-1.0.0.tgz"], "{flag}");
        assert!(!root.join("app-1.0.0.tgz").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/pack.js "dry run", combined with
// the shared force warning and common non-interactive CLI preferences.
#[test]
fn pack_dry_run_reports_only_the_effective_force_setting() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    for (args, warn) in [
        (&["--force"][..], true),
        (&["-f", "--no-force"], false),
        (&["-f", "--loglevel=error"], false),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["pack", "--dry-run", "--ignore-scripts", "--json"])
            .args(["--offline", "--no-fund", "--no-audit", "--no-progress"])
            .arg("--no-update-notifier")
            .args(["--loglevel=warn", "--color=always"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["demo"]["filename"], "demo-1.0.0.tgz");
        let err = String::from_utf8_lossy(&out.stderr);
        let title = "\x1b[94musing --force\x1b[39m Recommended protections disabled.";
        assert_eq!(err.contains(title), warn, "{err}");
        assert!(!root.join("demo-1.0.0.tgz").exists());
    }
}

// npm/cli@7acc3775 pack.js validates the normalized directory manifest
// before checking for a name and version, including during dry runs.
#[test]
fn pack_rejects_falsy_content_before_name_and_version_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    for input in ["null", "false", "0", "\"\""] {
        fs::write(&file, input).unwrap();
        let text = run(root, &["--dry-run", "--json", "--offline"], false);
        let report: Value = serde_json::from_str(&text).unwrap();
        let summary = "Can not normalize without content";
        assert_eq!(report["error"], json!({"summary":summary,"detail":""}));
        assert_eq!(fs::read_to_string(&file).unwrap(), input);
    }
}

// npm/cli@7acc3775 pack.js calls pacote.manifest for directory and file
// inputs. Only the directory request wraps a package.json read error.
#[cfg(unix)]
#[test]
fn pack_distinguishes_directory_and_archive_path_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("file"), "original").unwrap();
    fs::create_dir_all(root.join("broken/package.json")).unwrap();
    fs::create_dir(root.join("bad.tgz")).unwrap();
    for (spec, code, manifest) in [
        ("./file", "ENOTDIR", true),
        ("./file/sub", "ENOTDIR", true),
        ("./file/a.tgz", "ENOTDIR", false),
        ("./broken", "EISDIR", true),
        ("./bad.tgz", "EISDIR", false),
    ] {
        let args = ["--json", "--offline", "--allow-file=all", "--dry-run", spec];
        let text = run(root, &args, false);
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["error"]["code"], code, "{text}");
        let summary = report["error"]["summary"].as_str().unwrap();
        let prefix = "Could not read package.json: Error: ";
        assert_eq!(summary.starts_with(prefix), manifest);
        let detail = summary.strip_prefix(prefix).unwrap_or(summary);
        if code == "EISDIR" {
            assert_eq!(detail, "EISDIR: illegal operation on a directory, read");
        } else {
            assert!(detail.starts_with("ENOTDIR: not a directory, open '"));
            let suffix = if manifest {
                "/package.json'"
            } else {
                "/a.tgz'"
            };
            assert!(detail.ends_with(suffix), "{summary}");
        }
    }
    assert_eq!(fs::read(root.join("file")).unwrap(), b"original");
    assert!(root.join("broken/package.json").is_dir());
    assert!(root.join("bad.tgz").is_dir());
}

// npm/cli@7acc3775 pack.js reads json from npm.config, including on
// dry runs. The exit handler uses the same options for manifest failures.
#[test]
fn pack_honors_configured_json_and_explicit_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    let config = "json=true\ndry-run=true\nloglevel=silent\n";
    fs::write(root.join(".npmrc"), config).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["pack", "--offline", "--ignore-scripts"])
            .args(args)
            .env_remove("NPM_CONFIG_JSON")
            .env_remove("npm_config_json")
            .env_remove("NPM_CONFIG_LOGLEVEL")
            .env_remove("npm_config_loglevel")
            .env("npm_config_cache", root.join("cache"))
            .env("HOME", root)
            .output()
            .unwrap()
    };
    let out = invoke(&[]);
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["demo"]["filename"], "demo-1.0.0.tgz");
    let disabled: &[&[&str]] = &[&["--no-json"], &["--json", "false"], &["--json=false"]];
    for args in disabled {
        let out = invoke(args);
        assert!(out.status.success(), "{out:?}");
        let name = String::from_utf8_lossy(&out.stdout);
        assert_eq!(name.trim(), "demo-1.0.0.tgz");
    }
    let out = invoke(&["./missing"]);
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert!(!root.join("demo-1.0.0.tgz").exists());
}

// npm/cli@7acc3775 definitions.js pack-destination and set-envs.js.
// The prepack hook sees the configured string, not a canonical output path.
#[test]
fn prepack_receives_the_effective_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"demo", "version":"1.0.0",
        "scripts":{"prepack":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("probe.cjs"),
        "require('fs').writeFileSync('seen', process.env.npm_config_pack_destination ?? '-')",
    )
    .unwrap();
    for (project, cli, expected) in [
        ("", ".", "-"),
        ("pack-destination=project", "", "project"),
        ("pack-destination=project", "dist", "dist"),
        ("pack-destination=project", ".", "."),
    ] {
        fs::write(root.join(".npmrc"), project).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .env_remove("npm_config_pack_destination")
            .env_remove("NPM_CONFIG_PACK_DESTINATION")
            .args(["pack", "--dry-run", "--offline", "--ignore-scripts=false"]);
        if !cli.is_empty() {
            cmd.args(["--pack-destination", cli]);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let seen = root.join("seen");
        assert_eq!(fs::read_to_string(&seen).unwrap(), expected);
        fs::remove_file(seen).unwrap();
    }
    assert!(!root.join("project").exists());
    assert!(!root.join("dist").exists());
}

// npm/cli@7acc3775 workspaces/libnpmpack/lib/index.js calls writeFile
// for both a directory and a tarball spec. Use a regular file as the
// umask reference without changing the test process's global umask.
#[cfg(unix)]
#[test]
fn packed_files_follow_umask_and_keep_existing_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dist = root.join("dist");
    fs::create_dir(&dist).unwrap();
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    let file = root.join("package.json");
    fs::write(&file, pkg).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dest = dist.join("demo-1.0.0.tgz");
    for spec in [".", "./input.tgz"] {
        let args = ["--pack-destination", "dist", "--ignore-scripts", spec];
        run(root, &args, true);
        assert_eq!(mode(&dest), mode(&file), "{spec}");
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o640)).unwrap();
        run(root, &args, true);
        assert_eq!(mode(&dest), 0o640, "{spec}");
        if spec == "." {
            fs::rename(&dest, root.join("input.tgz")).unwrap();
        } else {
            let expected = fs::read(root.join("input.tgz")).unwrap();
            assert_eq!(fs::read(&dest).unwrap(), expected);
        }
    }
}

// npm/cli@7acc3775 workspaces/libnpmpack/lib/index.js writes only on real runs.
#[cfg(unix)]
#[test]
fn pack_directory_collision_reports_open_without_replacing_contents() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dist = root.join("dist");
    let dest = dist.join("demo-1.0.0.tgz");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("keep"), "original").unwrap();
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let args = ["--json", "--ignore-scripts", "--pack-destination", "dist"];
    let mut dry = args.to_vec();
    dry.push("--dry-run");
    run(&root, &dry, true);
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&root)
        .arg("pack")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(235), "{out:?}");
    let error: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["error"]["code"], "EISDIR");
    let path = dest.display();
    let summary = format!("EISDIR: illegal operation on a directory, open '{path}'");
    assert_eq!(error["error"]["summary"], summary);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("mod error syscall open"), "{stderr}");
    assert!(stderr.contains(&format!("mod error path {path}")), "{stderr}");
    assert_eq!(fs::read_to_string(dest.join("keep")).unwrap(), "original");
    assert_eq!(fs::read_dir(dist).unwrap().count(), 1);
}

// npm/cli@7acc3775 workspaces/libnpmpack/lib/index.js orders prepack,
// tarball creation, writeFile and postpack within each selected package.
#[test]
fn prepack_may_create_the_destination_and_write_errors_prevent_postpack() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"demo", "version":"1.0.0",
        "scripts":{"prepack":"node prepare.cjs", "postpack":"node after.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("prepare.cjs"),
        "require('fs').mkdirSync('dist', {recursive:true})",
    )
    .unwrap();
    fs::write(
        root.join("after.cjs"),
        "require('fs').writeFileSync('done', 'ok')",
    )
    .unwrap();
    let args = ["--offline", "--json", "--no-foreground-scripts"];
    let pack = |dir: &str, ok| {
        let mut flags = args.to_vec();
        flags.extend(["--pack-destination", dir]);
        let output = run(root, &flags, ok);
        serde_json::from_str::<Value>(&output).unwrap()
    };
    pack("dist", true);
    assert!(root.join("dist/demo-1.0.0.tgz").is_file());
    assert!(root.join("done").is_file());
    fs::remove_file(root.join("done")).unwrap();
    assert_eq!(pack("absent", false)["error"]["code"], "ENOENT");
    assert!(!root.join("done").exists());
    assert!(!root.join("absent").exists());
}

// npm/cli@7acc3775 nopt/lib/nopt-lib.js parse() and the String definition
// of pack-destination. A switch-shaped directory must not consume dry-run.
#[test]
fn missing_pack_destination_leaves_switches_and_separators_active() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let name = "demo-1.0.0.tgz";
    let trap = root.join("--dry-run");
    fs::create_dir(&trap).unwrap();
    for args in [
        ["pack", "--pack-destination", "--dry-run"],
        ["--pack-destination", "--dry-run", "pack"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), name);
        assert!(!root.join(name).exists());
        assert!(!trap.join(name).exists());
    }
    run(root, &["--pack-destination=--dry-run"], true);
    assert!(!root.join(name).exists());
    assert!(!trap.join(name).exists());
    fs::create_dir(root.join("true")).unwrap();
    run(root, &["--pack-destination", "--", "."], true);
    assert!(root.join("true").join(name).is_file());
    run(root, &["--pack-destination"], true);
    assert!(root.join(name).is_file());
}

// npm/cli@7acc3775 nopt parse() binds a negated String to "false";
// only Boolean operands invert it, leaving the package spec untouched.
#[test]
fn negated_pack_destination_uses_the_literal_boolean_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    for (mut args, dir) in [
        (vec!["--no-pack-destination"], "false"),
        (vec!["--no-pack-destination", "false"], "true"),
        (vec!["--no-pack-destination=true"], "false"),
    ] {
        let dest = root.join(dir);
        fs::create_dir_all(&dest).unwrap();
        args.push(".");
        run(root, &args, true);
        fs::remove_file(dest.join("demo-1.0.0.tgz")).unwrap();
        assert!(!root.join("demo-1.0.0.tgz").exists());
    }
}

// npm/cli@7acc3775 test/lib/commands/pack.js "foreground-scripts defaults
// to true" and @npmcli/config set-envs.js. Both flag forms reach prepack.
#[test]
fn pack_scalar_options_are_configuration_not_additional_packages() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = json!({
        "name":"demo", "version":"1.0.0",
        "scripts":{"prepack":"node probe.cjs"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let probe = r#"const e = process.env
const values = [e.npm_config_scope, e.npm_config_save_prefix,
  e.npm_config_tag, e.npm_config_user_agent]
require('fs').writeFileSync('seen', JSON.stringify(values))"#;
    fs::write(root.join("probe.cjs"), probe).unwrap();
    let args = [
        "--scope",
        "team",
        "--save-prefix=~",
        "--tag",
        "alpha",
        "--user-agent=probe",
        "--offline",
        "--dry-run",
    ];
    run(root, &args, true);
    let seen = fs::read(root.join("seen")).unwrap();
    let values: Value = serde_json::from_slice(&seen).unwrap();
    assert_eq!(values, json!(["team", "~", "alpha", "probe"]));
    let bare = ["--scope", "--save-prefix", "--tag", "--user-agent"];
    let mut args = bare.to_vec();
    args.extend(["--offline", "--dry-run"]);
    run(root, &args, true);
    assert!(!root.join("demo-1.0.0.tgz").exists());
}

// npm/cli@7acc3775 lib/commands/pack.js resolves all pacote manifests
// before libnpmpack runs the first hook or publishes any archive.
#[test]
fn invalid_bins_in_a_later_pack_request_prevent_earlier_side_effects() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = root.join("first");
    let last = root.join("last");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&last).unwrap();
    let valid = json!({
        "name":"first", "version":"1.0.0",
        "scripts":{"prepack":"echo started > marker"}
    });
    fs::write(first.join("package.json"), valid.to_string()).unwrap();
    for (bad, summary) in [
        (
            json!({"name":"last","version":"1.0.0","bin":[1]}),
            r#"The "path" argument must be of type string. Received type number (1)"#,
        ),
        (
            json!({"name":"last","version":"1.0.0","directories":{"bin":true}}),
            "ref.replace is not a function",
        ),
    ] {
        fs::write(last.join("package.json"), bad.to_string()).unwrap();
        for option in ["--ignore-scripts=false", "--ignore-scripts"] {
            let args = ["--json", "--silent", "--offline", option, "./first", "./last"];
            let output = run(root, &args, false);
            let report: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(report["error"]["summary"], summary);
            assert!(!first.join("marker").exists());
            assert!(!root.join("first-1.0.0.tgz").exists());
            assert!(!root.join("last-1.0.0.tgz").exists());
        }
    }
}

// npm/cli 7acc3775 pack.js and workspaces/libnpmpack/lib/index.js read
// separate manifests. getContents uses the old identity for the report.
#[test]
fn earlier_pack_hooks_can_replace_the_next_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = root.join("first");
    let last = root.join("last");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&last).unwrap();
    let start = json!({
        "name":"first","version":"1.0.0",
        "scripts":{"prepack":"node refresh.cjs"}
    });
    fs::write(first.join("package.json"), start.to_string()).unwrap();
    let hook = r#"const fs = require('fs')
fs.copyFileSync('../replacement.json', '../last/package.json')"#;
    fs::write(first.join("refresh.cjs"), hook).unwrap();
    let before = json!({
        "name":"last","version":"1.0.0",
        "scripts":{"prepack":"echo stale > marker"}
    });
    let after = json!({"name":"last","version":"2.0.0"});
    fs::write(last.join("package.json"), before.to_string()).unwrap();
    fs::write(root.join("replacement.json"), after.to_string()).unwrap();
    let args = [
        "--json",
        "--offline",
        "--ignore-scripts=false",
        "--no-foreground-scripts",
        "./first",
        "./last",
    ];
    let report: Value = serde_json::from_str(&run(root, &args, true)).unwrap();
    assert_eq!(report["last"]["id"], "last@1.0.0");
    assert_eq!(report["last"]["filename"], "last-1.0.0.tgz");
    assert!(root.join("first-1.0.0.tgz").is_file());
    assert!(root.join("last-2.0.0.tgz").is_file());
    assert!(!root.join("last-1.0.0.tgz").exists());
    assert!(!last.join("marker").exists());

    // The first archive is already on disk when the second read fails.
    // pack.js has not yet flushed any successful reports or stale hooks.
    fs::remove_file(root.join("first-1.0.0.tgz")).unwrap();
    fs::remove_file(root.join("last-2.0.0.tgz")).unwrap();
    fs::write(last.join("package.json"), before.to_string()).unwrap();
    fs::write(root.join("replacement.json"), "null").unwrap();
    let report: Value = serde_json::from_str(&run(root, &args, false)).unwrap();
    let error = json!({"summary":"Can not normalize without content","detail":""});
    assert_eq!(report, json!({"error":error}));
    assert!(root.join("first-1.0.0.tgz").is_file());
    assert!(!root.join("last-1.0.0.tgz").exists());
    assert!(!root.join("last-2.0.0.tgz").exists());
    assert!(!last.join("marker").exists());
}

// npm/cli 7acc3775 workspaces/libnpmpack/test/index.js
// "writes tarball to file when dryRun === false" uses path.resolve.
#[test]
fn pack_resolves_cancelled_destination_segments_before_opening_the_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"demo","version":"1.0.0"}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    fs::create_dir(root.join("dist")).unwrap();
    let dest = root.join("dist/demo-1.0.0.tgz");
    for spec in [".", "./input.tgz"] {
        let args = [
            "--ignore-scripts",
            "--pack-destination",
            "missing/../dist",
            spec,
        ];
        assert_eq!(run(root, &args, true).trim(), "demo-1.0.0.tgz");
        assert!(!root.join("missing").exists());
        let input = root.join("input.tgz");
        if spec == "." {
            fs::rename(&dest, input).unwrap();
        } else {
            assert_eq!(fs::read(&dest).unwrap(), fs::read(input).unwrap());
        }
    }
}
