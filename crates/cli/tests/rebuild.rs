use std::{fs, process::Command};
#[test]
fn ignore_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("node_modules/a");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","dependencies":{"a":"*"},"allowScripts":{"a":true}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"install":"echo ran > marker"}}"#,
    )
    .unwrap();
    for args in [
        &["rebuild", "--ignore-scripts", "--json"][..],
        &["--ignore-scripts", "true", "rb", "--bin-links", "false"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(!child.join("marker").exists());
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            "rebuilt dependencies successfully"
        );
    }
}

// npm/cli test/lib/commands/rebuild.js, using real bin links.
#[test]
fn select_bins_by_name_range_or_directory() {
    for (spec, direct, nested) in [
        ("b", true, true),
        ("b@2", false, true),
        ("file:node_modules/b", true, false),
        ("b@3", false, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("package.json"), "{}").unwrap();
        for (location, name, version) in [
            ("node_modules/a", "a", "1.0.0"),
            ("node_modules/b", "b", "1.0.0"),
            ("node_modules/a/node_modules/b", "b", "2.0.0"),
        ] {
            let child = root.join(location);
            fs::create_dir_all(&child).unwrap();
            fs::write(
                child.join("package.json"),
                serde_json::json!({"name":name,"version":version,"bin":"index.js"}).to_string(),
            )
            .unwrap();
            fs::write(child.join("index.js"), "#!/usr/bin/env node\n").unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["rebuild", spec])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "rebuilt dependencies successfully"
        );
        assert!(!root.join("node_modules/.bin/a").exists());
        assert_eq!(root.join("node_modules/.bin/b").exists(), direct, "{spec}");
        assert_eq!(
            root.join("node_modules/a/node_modules/.bin/b").exists(),
            nested,
            "{spec}"
        );
    }
}

#[test]
fn reject_non_semver_registry_and_git_specifiers() {
    let dir = tempfile::tempdir().unwrap();
    for spec in ["git+ssh://github.com/npm/arborist", "a@latest"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["rebuild", spec])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("only supports SemVer version/range specifiers"),
            "{out:?}"
        );
    }
}

fn canvas(root: &std::path::Path) {
    let dir = root.join("node_modules/canvas");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"canvas","version":"1.0.0","scripts":{"install":"echo install > ran"}}"#,
    )
    .unwrap();
}

// test/lib/commands/rebuild.js:249
#[test]
fn reject_extraneous_before_running_scripts() {
    for extra in [vec![], vec!["canvas"]] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"host","version":"1.0.0"}"#,
        )
        .unwrap();
        canvas(root);
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["rebuild", "--strict-allow-scripts"])
            .args(extra)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("ESTRICTALLOWSCRIPTS"), "{stderr}");
        assert!(stderr.contains("canvas@1.0.0"), "{stderr}");
        assert!(!root.join("node_modules/canvas/ran").exists());
    }
}

// test/lib/commands/rebuild.js:299
#[test]
fn approved_install_without_advisory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut host = serde_json::json!({
        "name":"host","version":"1.0.0","dependencies":{"canvas":"1.0.0"}
    });
    let lock = serde_json::json!({
        "name":"host","version":"1.0.0","requires":true,"lockfileVersion":3,
        "packages":{"":host,"node_modules/canvas":{
            "version":"1.0.0","hasInstallScript":true,
            "resolved":"https://registry.npmjs.org/canvas/-/canvas-1.0.0.tgz"
        }}
    });
    host["allowScripts"] = serde_json::json!({"canvas":true});
    fs::write(root.join("package.json"), host.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    canvas(root);
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("rebuild")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("warn rebuild"));
    assert!(root.join("node_modules/canvas/ran").is_file());
}

// npm/cli test/lib/commands/rebuild.js:6. Check the actual files rather
// than the truthiness of callbacks. Exercise both script policy outcomes.
#[test]
fn no_args() {
    for approved in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        let mut host = serde_json::json!({});
        let mut packages = serde_json::json!({});
        for name in ["a", "b"] {
            let dir = modules.join(name);
            fs::create_dir_all(&dir).unwrap();
            let package = serde_json::json!({
                "name":name,"version":"1.0.0","bin":"cwd",
                "scripts":{"preinstall":"node -e \"require('fs').writeFileSync('cwd', '')\""}
            });
            fs::write(dir.join("package.json"), package.to_string()).unwrap();
            assert!(!dir.join("cwd").exists());
            assert!(!modules.join(".bin").join(name).exists());
            if approved {
                host["dependencies"][name] = "1.0.0".into();
                host["allowScripts"][name] = true.into();
                packages[format!("node_modules/{name}")] = serde_json::json!({
                    "version":"1.0.0","hasInstallScript":true,
                    "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")
                });
            }
        }
        if approved {
            packages[""] = host.clone();
            let lock = serde_json::json!({"lockfileVersion":3,"packages":packages});
            fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        }
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg("rebuild")
            .current_dir(root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            "rebuilt dependencies successfully"
        );
        for name in ["a", "b"] {
            assert_eq!(modules.join(name).join("cwd").is_file(), approved);
            assert_eq!(modules.join(".bin").join(name).is_file(), approved);
        }
    }
}

#[test]
fn mismatched_registry_pin_does_not_authorize_rebuild() {
    for url in [
        "https://registry.npmjs.org/other/-/other-1.0.0.tgz",
        "https://example.org/canvas/-/canvas-1.0.0.tgz",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let host = serde_json::json!({
            "name":"host","version":"1.0.0","dependencies":{"canvas":"1.0.0"},
            "allowScripts":{"canvas":true}
        });
        let lock = serde_json::json!({
            "lockfileVersion":3,"packages":{"":host,"node_modules/canvas":{
                "version":"1.0.0","hasInstallScript":true,"resolved":url
            }}
        });
        fs::write(root.join("package.json"), host.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        canvas(root);
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["rebuild", "--strict-allow-scripts"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("ESTRICTALLOWSCRIPTS"));
        assert!(!root.join("node_modules/canvas/ran").exists());
    }
}

#[test]
fn node_gyp_path_named_global_does_not_retarget_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("node_modules/demo");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","dependencies":{"demo":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"demo","version":"1.0.0","bin":"demo.js"}"#,
    )
    .unwrap();
    fs::write(child.join("demo.js"), "#!/usr/bin/env node\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_prefix", root.join("prefix"))
        .args(["rb", "--node-gyp", "--global", "--ignore-scripts", "demo"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(root.join("node_modules/.bin/demo").is_file());
    assert!(!root.join("prefix/bin/demo").exists());
}

#[test]
fn invalid_rebuild_alias_specs_use_an_uncoded_error() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .args(["rb", "demo@latest", "--silent", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["error"],
        serde_json::json!({
             "summary":"`mod rebuild` only supports SemVer version/range specifiers",
             "detail":""
        })
    );
}

// npm/cli 7acc3775 test/lib/commands/rebuild.js "filter must be a semver
// version/range, or directory" and "filter by pkg name" after nopt's --.
#[test]
fn rebuild_validates_literal_filters_before_running_install_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = serde_json::json!({
        "name":"app","dependencies":{"a":"1.0.0","b":"1.0.0"},
        "allowScripts":{"a":true,"b":true}
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    // direct_registry_pin requires exact versions in both manifests
    // when the fixture has no integrity field, as in no_args.
    let mut packages = serde_json::json!({"":project});
    for name in ["a", "b"] {
        packages[format!("node_modules/{name}")] = serde_json::json!({
            "version":"1.0.0","hasInstallScript":true,
            "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")
        });
        let dir = root.join("node_modules").join(name);
        fs::create_dir_all(&dir).unwrap();
        let pkg = serde_json::json!({
            "name":name,"version":"1.0.0","scripts":{"install":"echo ran > marker"}
        });
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let lock = serde_json::json!({"lockfileVersion":3,"packages":packages});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let rebuild = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["rebuild", "--offline"])
            .args(args)
            .output()
            .unwrap()
    };
    let a = root.join("node_modules/a/marker");
    let b = root.join("node_modules/b/marker");
    for args in [&["-"][..], &["--", "--long"], &["a", "--", "--long"]] {
        let out = rebuild(args);
        assert!(!out.status.success(), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let message = "only supports SemVer version/range specifiers";
        assert!(err.contains(message), "{err}");
        assert!(!a.exists() && !b.exists());
    }
    let out = rebuild(&["--", "a"]);
    assert!(out.status.success(), "{out:?}");
    assert!(a.is_file(), "{out:?}");
    assert!(!b.exists(), "{out:?}");
}

// npm/cli 7acc3775 test/lib/commands/rebuild.js "emits blocked warning
// for unreviewed install scripts". Only log.warn follows the log level.
#[test]
fn rebuild_log_level_controls_warnings_without_authorizing_scripts() {
    for global in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let prefix = root.join("global");
        let base = if global {
            if cfg!(windows) {
                prefix.clone()
            } else {
                prefix.join("lib")
            }
        } else {
            root.to_owned()
        };
        fs::write(root.join("package.json"), r#"{"name":"host"}"#).unwrap();
        canvas(&base);
        for (args, warn) in [
            (&["--quiet"][..], true),
            // lib/commands/rebuild.js uses output.standard even in JSON mode.
            (&["--json"], true),
            (&["--silent", "--json"], false),
            (&["--long", "--parseable"], true),
            (&["--no-json", "--no-foreground-scripts"], true),
            (&["--no-rebuild-bundle", "--no-ignore-scripts"], true),
            (&["--color", "always"], true),
            (&["--loglevel=error"], false),
            (&["--silent"], false),
            (&["-s", "--loglevel", "warn"], true),
        ] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .arg("rebuild");
            if global {
                cmd.args(["-g", "--prefix"]).arg(&prefix);
            }
            let out = cmd.args(args).output().unwrap();
            assert!(out.status.success(), "{args:?} {out:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            let prefix = if args.contains(&"always") {
                "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94mrebuild\x1b[39m"
            } else {
                "mod warn rebuild"
            };
            let message = format!("{prefix} 1 package had install scripts blocked");
            assert_eq!(err.contains(&message), warn, "{global} {args:?} {err}");
            assert_eq!(out.stdout, b"rebuilt dependencies successfully\n");
            assert!(!base.join("node_modules/canvas/ran").exists());
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/rebuild.js
// "rebuild <name> never targets a bundled dependency". The same inBundle
// guard precedes directory matching in Rebuild.isNode.
#[test]
fn rebuild_never_selects_a_bundled_package_directly() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parent = root.join("node_modules/parent");
    let bundled = parent.join("node_modules/bcrypt");
    fs::create_dir_all(&bundled).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"host","version":"1.0.0","dependencies":{"parent":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        parent.join("package.json"),
        serde_json::json!({
            "name":"parent","version":"1.0.0",
            "bundleDependencies":["bcrypt"],"dependencies":{"bcrypt":"1.0.0"}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        bundled.join("package.json"),
        serde_json::json!({
            "name":"bcrypt","version":"1.0.0","bin":"index.js",
            "scripts":{"install":"echo ran > ran"}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(bundled.join("index.js"), "#!/usr/bin/env node\n").unwrap();
    for spec in ["bcrypt", "file:node_modules/parent/node_modules/bcrypt"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["rebuild", spec])
            .output()
            .unwrap();
        assert!(out.status.success(), "{spec} {out:?}");
        assert!(!bundled.join("ran").exists());
        assert!(!parent.join("node_modules/.bin/bcrypt").exists());
        assert!(!parent.join("node_modules/.bin/bcrypt.cmd").exists());
    }
}

// npm/cli 7acc3775 lib/commands/rebuild.js and workspaces/config/lib/
// definitions/definitions.js. Legacy selectors are config, never package filters.
#[test]
fn rebuild_reports_deprecated_dependency_flags_in_both_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    fs::write(root.join("package.json"), r#"{"name":"host"}"#).unwrap();
    canvas(root);
    let global = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    canvas(&global);
    for is_global in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["rebuild", "--ignore-scripts"]);
        if is_global {
            cmd.args(["-g", "--prefix"]).arg(&prefix);
        }
        let out = cmd
            .args(["--only", "prod", "--also=dev", "--no-optional"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        for name in ["only", "also", "optional"] {
            let warning = format!("mod warn config {name} ");
            assert_eq!(err.matches(&warning).count(), 1, "{err}");
        }
        assert_eq!(out.stdout, b"rebuilt dependencies successfully\n");
        assert!(!root.join("node_modules/canvas/ran").exists());
        assert!(!global.join("node_modules/canvas/ran").exists());
    }
}

// npm/cli 7acc3775 test/lib/base-cmd.js "validateCli errors on unknown
// file configs when strict-npmrc is set". Global rebuild skips the project
// layer, and both modes honor user and global config before opening bins.
#[test]
fn rebuild_validates_explicit_config_paths_before_filtering_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    canvas(root);
    canvas(&modules);
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(root.join(".npmrc"), "bogus-project-key=private\n").unwrap();
    let file = root.join("settings");
    fs::write(&file, "bogus-file-key=opaque\n").unwrap();
    for global in [false, true] {
        for setting in ["--userconfig", "--globalconfig"] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(root)
                .env("HOME", root.join("home"))
                .env("USERPROFILE", root.join("home"))
                .args(["rebuild", "--strict-npmrc", "--ignore-scripts"]);
            if global {
                cmd.args(["-g", "--prefix"]).arg(&prefix);
            }
            let out = cmd.arg(setting).arg(&file).arg("canvas").output().unwrap();
            assert!(!out.status.success(), "{global} {setting} {out:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("EUNKNOWNCONFIG"), "{err}");
            assert!(err.contains("bogus-file-key"), "{err}");
            assert_eq!(err.contains("bogus-project-key"), !global, "{err}");
            assert!(!err.contains("opaque"), "{err}");
            assert!(!err.contains("=private"), "{err}");
            assert!(out.stdout.is_empty());
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/rebuild.js "filter by directory".
#[test]
fn rebuild_resolves_the_tree_and_relative_directory_filters_from_distinct_roots() {
    for (args, linked) in [
        (vec!["b"], true),
        (vec!["file:../node_modules/b"], true),
        (vec!["file:node_modules/b"], false),
        (vec!["--prefix", "..", "file:../node_modules/b"], true),
        (vec!["--prefix", "..", "file:node_modules/b"], false),
        (vec!["--prefix", ".", "b"], false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("child");
        let dep = root.join("node_modules/b");
        fs::create_dir(&child).unwrap();
        fs::create_dir_all(&dep).unwrap();
        let owner = r#"{"name":"app","dependencies":{"b":"1.0.0"}}"#;
        let pkg = r#"{"name":"b","version":"1.0.0","bin":"index.js"}"#;
        fs::write(root.join("package.json"), owner).unwrap();
        fs::write(dep.join("package.json"), pkg).unwrap();
        fs::write(dep.join("index.js"), "#!/usr/bin/env node\n").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&child)
            .args(["rebuild", "--offline", "--ignore-scripts"])
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(root.join("node_modules/.bin/b").exists(), linked, "{args:?}");
        assert!(!child.join("node_modules").exists());
        assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), owner);
    }
}

// npm/cli 7acc3775 lib/commands/rebuild.js loads the actual tree before
// validating filters. Arborist reports the first component realpath cannot read.
#[test]
fn missing_rebuild_prefix_precedes_filter_validation_and_has_no_side_effects() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    fs::write(root.join("regular"), "untouched").unwrap();
    let cases = [
        ("missing/child", "ENOENT", "missing"),
        #[cfg(unix)]
        ("regular/part/child", "ENOTDIR", "regular/part"),
    ];
    for (prefix, code, first) in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["rebuild", "--prefix", prefix, "--offline", "--json"])
            .arg("b@latest")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["error"]["code"], code, "{body}");
        let summary = body["error"]["summary"].as_str().unwrap();
        let path = summary.split_once(", lstat '").unwrap().1;
        assert!(std::path::Path::new(path.trim_end_matches('\'')).ends_with(first));
        assert!(String::from_utf8_lossy(&out.stderr).contains("syscall lstat"));
        assert!(!root.join("missing").exists());
        assert!(!root.join("node_modules").exists());
        assert_eq!(fs::read_to_string(root.join("regular")).unwrap(), "untouched");
    }
}

// npm/cli 7acc3775 test/lib/commands/rebuild.js "global prefix" and
// workspaces/config's script-shell flattening for nullable overrides.
#[test]
fn global_rebuild_resets_the_user_script_shell_without_disabling_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let base = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    canvas(&base);
    let user = root.join("user.npmrc");
    fs::write(&user, "script-shell=missing-shell-for-rebuild\n").unwrap();
    let marker = base.join("node_modules/canvas/ran");
    for flag in [
        "--no-script-shell",
        "--script-shell=null",
        "--script-shell=false",
        "--script-shell=",
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["rebuild", "-g", "--prefix"])
            .arg(&prefix)
            .arg("--userconfig")
            .arg(&user)
            .args(["--offline", "--dangerously-allow-all-scripts", flag])
            .output()
            .unwrap();
        assert!(out.status.success(), "{flag}: {out:?}");
        assert!(marker.is_file(), "{flag}: {out:?}");
        fs::remove_file(&marker).unwrap();
    }
}

// npm/cli@7acc3775 rebuild.js "filter must be a semver version/range,
// or directory". The shared exit handler honors configuration on errors.
#[test]
fn rebuild_filter_errors_follow_project_output_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(root.join(".npmrc"), "json=true\nloglevel=silent\n").unwrap();
    for json in [true, false] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .env_remove("NPM_CONFIG_JSON")
            .env_remove("NPM_CONFIG_LOGLEVEL")
            .env_remove("npm_config_json")
            .env_remove("npm_config_loglevel")
            .args(["rb", "--ignore-scripts", "--offline", "demo@latest"]);
        if !json {
            cmd.arg("--no-json");
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        if json {
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let summary = "`mod rebuild` only supports SemVer version/range specifiers";
            assert_eq!(report["error"]["summary"], summary);
        } else {
            assert!(out.stdout.is_empty(), "{out:?}");
        }
    }
}
