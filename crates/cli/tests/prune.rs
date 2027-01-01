use std::{fs, process::Command};
#[test]
fn dry_run_preserves_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = root.join("node_modules/unused");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"unused","version":"1.0.0"}"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg("prune")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap()
    };
    assert!(!run(&[]).status.success());
    assert!(pkg.exists());
    fs::write(root.join("package.json"), r#"{"name":"fixture"}"#).unwrap();
    assert!(run(&["--dry-run"]).status.success());
    assert!(pkg.exists());
    assert!(run(&[]).status.success());
    assert!(!pkg.exists());
}
#[test]
fn dedupe_and_preview() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = serde_json::json!({"name":"fixture","dependencies":{"x":"1","a":"1"}});
    let lock = serde_json::json!({"lockfileVersion":3,"packages":{
 "":pkg,"node_modules/x":{"version":"1.0.0"},"node_modules/a":{"version":"1.0.0","dependencies":{"x":"1"}},"node_modules/a/node_modules/x":{"version":"1.1.0"}}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join("package-lock.json");
    fs::write(&file, lock.to_string()).unwrap();
    let original = fs::read(&file).unwrap();
    for (name, flag) in [
        ("dedupe", Some("--dry-run=true")),
        ("dedupe", None),
        ("find-dupes", Some("--no-dry-run")),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args([name, "--json", "--package-lock-only"]);
        if let Some(arg) = flag {
            cmd.arg(arg);
        } else {
            cmd.env("npm_config_dry_run", "true");
        }
        let result = cmd.current_dir(root).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["removed"],
            1
        );
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    for cmd in ["find-dupes", "dedupe"] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args([cmd, "--json=true", "--dry-run", "--package-lock-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let plan = serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap();
        assert_eq!(plan["removed"], 1);
        assert_eq!(plan["remove"][0]["name"], "x");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    for cmd in ["find-dupes", "dedupe"] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args([cmd, "--json", "--package-lock-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["removed"],
            1
        );
        let current: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            current["packages"]
                .get("node_modules/a/node_modules/x")
                .is_some(),
            cmd == "find-dupes"
        );
    }
}

#[test]
fn partial_prune_preserves_only_matching_locked_sources() {
    for drift in ["none", "version", "dependencies"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let modules = root.join("node_modules");
        let host = serde_json::json!({
            "name":"host","version":"1.0.0","dependencies":{"keep":"1"},
            "devDependencies":{"tool":"2"}
        });
        let resolved = "https://registry.npmjs.org/keep/-/keep-1.0.0.tgz";
        let public = serde_json::json!({
            "name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,
            "packages":{"":host,"node_modules/keep":{"version":"1.0.0","resolved":resolved},
                "node_modules/tool":{"version":"2.0.0","dev":true}}
        });
        let mut keep = serde_json::json!({
            "name":"keep","version":"1.0.0","_resolved":"https://invalid.example/local"
        });
        if drift == "version" {
            keep["version"] = "1.0.1".into();
        } else if drift == "dependencies" {
            keep["dependencies"] = serde_json::json!({"other":"1"});
        }
        let tool = serde_json::json!({"name":"tool","version":"2.0.0"});
        for pkg in [keep, tool] {
            let dir = modules.join(pkg["name"].as_str().unwrap());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let hidden = modules.join(".package-lock.json");
        fs::write(&hidden, "{}").unwrap();
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        let lock = root.join("package-lock.json");
        fs::write(&lock, public.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["prune", "--omit=dev"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{drift}: {out:?}");
        assert!(!modules.join("tool").exists());
        assert!(modules.join("keep/package.json").is_file());
        assert_eq!(fs::read_to_string(&lock).unwrap(), public.to_string());
        if drift == "none" {
            let data: serde_json::Value =
                serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert_eq!(data["lockfileVersion"], 3);
            assert_eq!(data["packages"].as_object().unwrap().len(), 1);
            assert_eq!(data["packages"]["node_modules/keep"]["resolved"], resolved);
        } else {
            assert!(!hidden.exists(), "{drift}");
        }
    }
}

#[cfg(unix)]
#[test]
fn lock_only_prune_never_retires_payloads_or_bins() {
    use serde_json::{Value, json};
    use std::{
        os::unix::fs::{MetadataExt, symlink},
        path::Path,
    };

    fn stamp(p: &Path) -> (u64, i64, i64, u32, Vec<u8>) {
        let m = fs::symlink_metadata(p).unwrap();
        let body = if m.file_type().is_symlink() {
            fs::read_link(p)
                .unwrap()
                .into_os_string()
                .into_encoded_bytes()
        } else if m.is_dir() {
            Vec::new()
        } else {
            fs::read(p).unwrap()
        };
        (m.ino(), m.mtime(), m.mtime_nsec(), m.mode(), body)
    }

    for mode in [
        "flag",
        "npmrc",
        "no-save",
        "no-package-lock",
        "dry",
        "ordinary",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let pkg = root.join("node_modules/yes");
        let bin = root.join("node_modules/.bin");
        fs::create_dir_all(&pkg).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let host = json!({"name":"host","version":"1.0.0","devDependencies":{"yes":"1.0.0"}});
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        fs::write(
            pkg.join("package.json"),
            r#"{"name":"yes","version":"1.0.0","bin":{"yes":"yes.js"}}"#,
        )
        .unwrap();
        fs::write(pkg.join("yes.js"), "process.exit(0)\n").unwrap();
        symlink("../yes/yes.js", bin.join("yes")).unwrap();
        let files = [
            pkg.clone(),
            pkg.join("package.json"),
            pkg.join("yes.js"),
            bin.clone(),
            bin.join("yes"),
        ];
        let baseline = files.each_ref().map(|path| stamp(path));
        let lock = root.join("package-lock.json");
        let hidden = root.join("node_modules/.package-lock.json");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args([
            "prune",
            "--offline",
            "--no-audit",
            "--no-fund",
            "--ignore-scripts",
            "--omit=dev",
            "--json",
        ])
        .env("HOME", temp.path())
        .env("npm_config_userconfig", temp.path().join("user-npmrc"))
        .env("npm_config_globalconfig", temp.path().join("global-npmrc"))
        .current_dir(&root);
        if mode == "npmrc" {
            fs::write(root.join(".npmrc"), "package-lock-only=true\n").unwrap();
        } else if mode != "ordinary" {
            cmd.arg("--package-lock-only");
        }
        if let Some(extra) = match mode {
            "no-save" => Some("--no-save"),
            "no-package-lock" => Some("--no-package-lock"),
            "dry" => Some("--dry-run"),
            _ => None,
        } {
            cmd.arg(extra);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{mode}: {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        if mode == "ordinary" {
            assert_eq!(report["removed"], 1);
            assert!(!pkg.exists());
            assert!(bin.join("yes").symlink_metadata().is_err());
            continue;
        }
        assert_eq!(report["removed"], 0, "{mode}");
        assert_eq!(report["remove"], json!([]));
        assert_eq!(
            files.each_ref().map(|p| stamp(p)),
            baseline,
            "{mode}: installed files changed"
        );
        for (path, expected) in [
            (&lock, mode != "no-save" && mode != "dry"),
            (&hidden, mode != "dry"),
        ] {
            assert_eq!(path.is_file(), expected, "{mode}: {}", path.display());
            if expected {
                let doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
                assert_eq!(doc["lockfileVersion"], 3);
                if mode == "no-save" {
                    assert!(doc.get("name").is_none() && doc.get("version").is_none());
                } else {
                    assert_eq!(doc["name"], "host");
                    assert_eq!(doc["version"], "1.0.0");
                }
                assert_eq!(doc["packages"]["node_modules/yes"]["dev"], true);
                assert_eq!(doc["packages"]["node_modules/yes"]["version"], "1.0.0");
                assert_eq!(
                    doc["packages"].as_object().unwrap().contains_key(""),
                    path == &lock
                );
            }
        }
    }
}

#[cfg(unix)]
mod fresh_plain_root_hidden {
    use super::*;
    use serde_json::{Value, json};
    use std::{
        os::unix::fs::{MetadataExt, symlink},
        path::Path,
    };

    // The unchanged stock npm 12.2.3 ordinary fresh hidden-lock oracle.
    const PUBLIC_DEV: &str = r#"{
  "name": "plain-root",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {
      "name": "plain-root",
      "version": "1.0.0",
      "dependencies": {
        "qs": "1.0.0"
      },
      "devDependencies": {
        "roottool": "1.0.0"
      }
    },
    "node_modules/qs": {
      "version": "1.0.0",
      "funding": {
        "url": "https://example.org/qs"
      }
    },
    "node_modules/roottool": {
      "version": "1.0.0",
      "dev": true,
      "funding": {
        "url": "https://example.org/roottool"
      }
    }
  }
}
"#;
    const HIDDEN: &str = r#"{
  "name": "plain-root",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "node_modules/qs": {
      "version": "1.0.0",
      "funding": {
        "url": "https://example.org/qs"
      }
    }
  }
}
"#;
    // Exact stock npm 12.2.3 measured bytes, no public-save header.
    const HEADERLESS: &str = r#"{
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "node_modules/qs": {
      "version": "1.0.0",
      "funding": {
        "url": "https://example.org/qs"
      }
    }
  }
}
"#;
    const ROOT_DEV: &str = r#"{"name":"plain-root","version":"1.0.0","dependencies":{"qs":"1.0.0"},"devDependencies":{"roottool":"1.0.0"}}"#;
    const KEEP: &str = r#"{"name":"qs","version":"1.0.0","funding":"https://example.org/qs"}"#;
    const TOOL: &str =
        r#"{"name":"roottool","version":"1.0.0","funding":"https://example.org/roottool"}"#;

    fn seed(root: &Path, omit: &str) {
        for (name, body) in [("qs", KEEP), ("roottool", TOOL)] {
            let pkg = root.join("node_modules").join(name);
            fs::create_dir_all(&pkg).unwrap();
            fs::write(pkg.join("package.json"), body).unwrap();
        }
        let manifest = if omit == "dev" {
            ROOT_DEV.to_owned()
        } else {
            ROOT_DEV.replace("devDependencies", "optionalDependencies")
        };
        fs::write(root.join("package.json"), manifest).unwrap();
    }

    fn stamp(path: &Path) -> (u64, u64, u32, i64, i64, Vec<u8>) {
        let meta = fs::symlink_metadata(path).unwrap();
        let body = if meta.file_type().is_symlink() {
            fs::read_link(path)
                .unwrap()
                .into_os_string()
                .into_encoded_bytes()
        } else if meta.is_dir() {
            Vec::new()
        } else {
            fs::read(path).unwrap()
        };
        (
            meta.dev(),
            meta.ino(),
            meta.mode(),
            meta.mtime(),
            meta.mtime_nsec(),
            body,
        )
    }

    fn run(root: &Path, home: &Path, omit: &str, extra: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .env_clear()
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("npm_config_userconfig", home.join("user-npmrc"))
            .env("npm_config_globalconfig", home.join("global-npmrc"))
            .env("npm_config_cache", home.join("cache"))
            .env("npm_config_prefix", home.join("prefix"))
            .env("npm_config_update_notifier", "false")
            .env("npm_config_color", "false")
            .current_dir(root)
            .args([
                "prune",
                "--offline",
                "--ignore-scripts",
                "--no-audit",
                "--json",
                "--loglevel=error",
                "--fund",
            ])
            .arg(format!("--omit={omit}"))
            .args(extra)
            .output()
            .unwrap();
        assert!(output.status.success(), "{omit} {extra:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            output.stdout,
            format!("{}\n", serde_json::to_string_pretty(&report).unwrap()).as_bytes()
        );
        report
    }

    #[test]
    fn fresh_saved_plain_partial_prune_matches_original_hidden() {
        for omit in ["dev", "optional"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap().join("project");
            let home = temp.path().join("home");
            fs::create_dir(&home).unwrap();
            seed(&root, omit);
            let kept = [
                root.join("package.json"),
                root.join("node_modules/qs"),
                root.join("node_modules/qs/package.json"),
            ];
            let before = kept.each_ref().map(|p| stamp(p));
            let public = root.join("package-lock.json");
            let hidden = root.join("node_modules/.package-lock.json");
            assert!(!public.exists() && !hidden.exists());
            let report = run(&root, &home, omit, &[]);
            let expected = json!({
                "add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":1,
                "remove":[{"name":"roottool","version":"1.0.0",
                    "path":root.join("node_modules/roottool")}],"removed":1
            });
            assert_eq!(report, expected);
            assert_eq!(
                serde_json::to_string_pretty(&report).unwrap(),
                serde_json::to_string_pretty(&expected).unwrap()
            );
            assert!(!root.join("node_modules/roottool").exists());
            assert_eq!(kept.each_ref().map(|p| stamp(p)), before);
            let expected_public = if omit == "dev" {
                PUBLIC_DEV.to_owned()
            } else {
                PUBLIC_DEV
                    .replace("devDependencies", "optionalDependencies")
                    .replace("\"dev\": true", "\"optional\": true")
            };
            assert_eq!(fs::read(&public).unwrap(), expected_public.as_bytes());
            assert_eq!(fs::read(&hidden).unwrap(), HIDDEN.as_bytes());
        }
    }

    #[test]
    fn fresh_unsaved_plain_partial_prune_matches_headerless_hidden() {
        for omit in ["dev", "optional"] {
            for flag in ["--no-save", "--no-package-lock"] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().canonicalize().unwrap().join("project");
                let home = temp.path().join("home");
                fs::create_dir(&home).unwrap();
                seed(&root, omit);
                let kept = [
                    root.join("package.json"),
                    root.join("node_modules/qs"),
                    root.join("node_modules/qs/package.json"),
                ];
                let before = kept.each_ref().map(|p| stamp(p));
                let public = root.join("package-lock.json");
                let hidden = root.join("node_modules/.package-lock.json");
                assert!(!public.exists() && !hidden.exists());
                let report = run(&root, &home, omit, &[flag]);
                let expected = json!({
                    "add":[],"added":0,"audited":0,"change":[],"changed":0,"funding":1,
                    "remove":[{"name":"roottool","version":"1.0.0",
                        "path":root.join("node_modules/roottool")}],"removed":1
                });
                assert_eq!(report, expected);
                assert_eq!(
                    serde_json::to_string_pretty(&report).unwrap(),
                    serde_json::to_string_pretty(&expected).unwrap()
                );
                assert!(!root.join("node_modules/roottool").exists());
                assert_eq!(kept.each_ref().map(|p| stamp(p)), before);
                assert!(
                    public
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                );
                assert!(hidden.symlink_metadata().unwrap().is_file());
                assert_eq!(fs::read(&hidden).unwrap(), HEADERLESS.as_bytes());
            }
        }
    }

    #[test]
    fn fresh_unsaved_plain_partial_prune_declines_unverified_metadata() {
        for flag in ["--no-save", "--no-package-lock"] {
            for label in [
                "public",
                "shrinkwrap",
                "yarn",
                "invalid-hidden",
                "ghost-hidden",
                "linked-hidden",
                "nested",
                "mixed-extraneous",
                "dry",
                "lock-only-dry",
            ] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().canonicalize().unwrap().join("project");
                let home = temp.path().join("home");
                fs::create_dir(&home).unwrap();
                seed(&root, "dev");
                let modules = root.join("node_modules");
                let keep = modules.join("qs");
                let public = root.join("package-lock.json");
                let hidden = modules.join(".package-lock.json");
                let sentinel = temp.path().join("sentinel");
                fs::write(&sentinel, "outside sentinel\n").unwrap();
                let sentinel_before = stamp(&sentinel);
                let mut protected = Vec::new();
                match label {
                    "public" => { fs::write(&public, PUBLIC_DEV).unwrap(); protected.push(public.clone()); }
                    "shrinkwrap" => { let p = root.join("npm-shrinkwrap.json"); fs::write(&p, PUBLIC_DEV).unwrap(); protected.push(p); }
                    "yarn" => { let p = root.join("yarn.lock"); fs::write(&p, "# frozen fixture\n").unwrap(); protected.push(p); }
                    "invalid-hidden" => fs::write(&hidden, "not JSON\n").unwrap(),
                    "ghost-hidden" => fs::write(&hidden, r#"{"lockfileVersion":3,"requires":true,"packages":{"node_modules/qs":{"version":"1.0.0"},"node_modules/roottool":{"version":"1.0.0","dev":true},"node_modules/ghost":{"version":"1.0.0"}}}"#).unwrap(),
                    "linked-hidden" => { symlink(&sentinel, &hidden).unwrap(); protected.push(hidden.clone()); }
                    "nested" => {
                        let mut manifest: Value = serde_json::from_str(KEEP).unwrap();
                        manifest["dependencies"] = json!({"nested":"1.0.0"});
                        fs::write(keep.join("package.json"), manifest.to_string()).unwrap();
                        let nested = keep.join("node_modules/nested");
                        fs::create_dir_all(&nested).unwrap();
                        fs::write(nested.join("package.json"), r#"{"name":"nested","version":"1.0.0"}"#).unwrap();
                        protected.extend([nested.clone(), nested.join("package.json")]);
                    }
                    "mixed-extraneous" => {
                        let extra = modules.join("extra"); fs::create_dir_all(&extra).unwrap();
                        fs::write(extra.join("package.json"), r#"{"name":"extra","version":"1.0.0"}"#).unwrap();
                    }
                    _ => {}
                }
                protected.extend([
                    root.join("package.json"),
                    keep.clone(),
                    keep.join("package.json"),
                ]);
                let dry = label.ends_with("dry");
                let tool = modules.join("roottool");
                let mut args = vec![flag];
                if dry {
                    protected.extend([
                        root.clone(),
                        modules.clone(),
                        tool.clone(),
                        tool.join("package.json"),
                    ]);
                    args.push("--dry-run");
                    if label == "lock-only-dry" {
                        args.push("--package-lock-only");
                    }
                }
                let before: Vec<_> = protected.iter().map(|p| stamp(p)).collect();
                let _ = run(&root, &home, "dev", &args);
                assert_eq!(
                    protected.iter().map(|p| stamp(p)).collect::<Vec<_>>(),
                    before,
                    "{label} {flag}"
                );
                assert_eq!(stamp(&sentinel), sentinel_before, "{label} {flag}");
                assert_eq!(tool.exists(), dry, "{label} {flag}");
                if label == "mixed-extraneous" {
                    assert!(!modules.join("extra").exists());
                }
                if label != "public" {
                    assert!(
                        public
                            .symlink_metadata()
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
                        "{label} {flag}"
                    );
                }
                if label != "linked-hidden" {
                    assert!(
                        hidden
                            .symlink_metadata()
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
                        "{label} {flag}"
                    );
                }
            }
        }
    }

    #[test]
    fn fresh_saved_plain_partial_prune_projection_is_conservative() {
        for (label, args) in [
            ("saved-bin", &[][..]),
            ("no-save", &["--no-save"][..]),
            ("no-lock", &["--no-package-lock"][..]),
            ("dry", &["--dry-run"][..]),
            ("lock-only-dry", &["--package-lock-only", "--dry-run"][..]),
            ("lock-only", &["--package-lock-only"][..]),
            ("extraneous", &[][..]),
            ("old-hidden", &[][..]),
            ("nested", &[][..]),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap().join("project");
            let home = temp.path().join("home");
            fs::create_dir(&home).unwrap();
            seed(&root, "dev");
            let modules = root.join("node_modules");
            let keep = modules.join("qs");
            let mut manifest: Value = serde_json::from_str(KEEP).unwrap();
            manifest["bin"] = json!({"qs":"qs.js"});
            // Harmless installed manifest metadata, not an authorized source.
            manifest["_resolved"] = json!("https://example.invalid/local-only.tgz");
            manifest["_integrity"] = json!(
                "sha512-a3tlm7F/6KLLZXDcpFVbA2n3Opidcu5nwF0EKRKvyyTEA0S6WhirhyBfZpLiit8rLiiSk5AMprp6RkdGivY7lA=="
            );
            if label == "nested" {
                manifest["dependencies"] = json!({"nested":"1.0.0"});
                let nested = keep.join("node_modules/nested");
                fs::create_dir_all(&nested).unwrap();
                fs::write(
                    nested.join("package.json"),
                    r#"{"name":"nested","version":"1.0.0"}"#,
                )
                .unwrap();
            }
            fs::write(keep.join("package.json"), manifest.to_string()).unwrap();
            fs::write(keep.join("qs.js"), "unchanged benign payload\n").unwrap();
            fs::create_dir(modules.join(".bin")).unwrap();
            symlink("../qs/qs.js", modules.join(".bin/qs")).unwrap();
            if label == "extraneous" {
                let extra = modules.join("extra");
                fs::create_dir(&extra).unwrap();
                fs::write(
                    extra.join("package.json"),
                    r#"{"name":"extra","version":"1.0.0"}"#,
                )
                .unwrap();
            }
            let public = root.join("package-lock.json");
            let hidden = modules.join(".package-lock.json");
            if label == "old-hidden" {
                fs::write(&hidden, "{}\n").unwrap();
            }
            let retained = [
                root.join("package.json"),
                keep.clone(),
                keep.join("package.json"),
                keep.join("qs.js"),
                modules.join(".bin"),
                modules.join(".bin/qs"),
            ];
            let before = retained.each_ref().map(|p| stamp(p));
            let tool = modules.join("roottool");
            let tool_files = [tool.clone(), tool.join("package.json")];
            let tool_before = tool_files.each_ref().map(|p| stamp(p));
            let parent_dirs = [root.clone(), modules.clone()];
            let parent_before = parent_dirs.each_ref().map(|p| stamp(p));
            let report = run(&root, &home, "dev", args);
            assert_eq!(retained.each_ref().map(|p| stamp(p)), before, "{label}");
            if label == "lock-only" || label.ends_with("dry") {
                assert_eq!(
                    tool_files.each_ref().map(|p| stamp(p)),
                    tool_before,
                    "{label}"
                );
            } else {
                assert!(!tool.exists(), "{label}");
            }
            if label.ends_with("dry") {
                assert_eq!(
                    parent_dirs.each_ref().map(|p| stamp(p)),
                    parent_before,
                    "{label}"
                );
            }
            if label.ends_with("dry") {
                assert!(!public.exists() && !hidden.exists(), "{label}");
                continue;
            }
            if matches!(label, "no-save" | "no-lock") {
                assert!(!public.exists(), "{label}");
                let data: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
                assert_eq!(data.as_object().unwrap().len(), 3);
                assert_eq!(data["lockfileVersion"], 3);
                assert_eq!(data["requires"], true);
                assert_eq!(data["packages"].as_object().unwrap().len(), 1);
                let retained = &data["packages"]["node_modules/qs"];
                assert_eq!(retained["version"], "1.0.0");
                assert_eq!(retained["bin"], json!({"qs":"qs.js"}));
                assert_eq!(retained["funding"], json!({"url":"https://example.org/qs"}));
                assert!(
                    ["resolved", "_resolved", "integrity", "_integrity"]
                        .iter()
                        .all(|key| retained.get(*key).is_none())
                );
                continue;
            }
            let public_data: Value = serde_json::from_slice(&fs::read(&public).unwrap()).unwrap();
            let kept = &public_data["packages"]["node_modules/qs"];
            assert!(
                ["resolved", "_resolved", "integrity", "_integrity"]
                    .iter()
                    .all(|key| kept.get(*key).is_none())
            );
            assert!(public_data["packages"]["node_modules/roottool"].is_object());
            if matches!(label, "saved-bin" | "lock-only") {
                let data: Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
                assert_eq!(data["name"], "plain-root");
                assert_eq!(data["version"], "1.0.0");
                assert_eq!(&data["packages"]["node_modules/qs"], kept);
                assert_eq!(
                    data["packages"].as_object().unwrap().len(),
                    if label == "lock-only" { 2 } else { 1 }
                );
                assert_eq!(report["removed"], if label == "lock-only" { 0 } else { 1 });
            } else {
                // The explicit fresh projection does not extend the old path
                // to existing hidden metadata, mixed extraneous removals or
                // nested placements. Other compatibility work is separate.
                assert!(!hidden.exists(), "{label}");
            }
        }
    }
}
