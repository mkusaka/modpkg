//! Global registration and local linking cases from npm/cli test/lib/commands/link.js.
use std::{fs, process::Command};
#[test]
fn scoped_registration_and_local_link() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let lib = dir.path().join("lib");
    let prefix = dir.path().join("global");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"@org/tool","version":"1.0.0","bin":{"tool":"tool.js"}}"#,
    )
    .unwrap();
    fs::write(lib.join("tool.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    let run = |dir: &std::path::Path, args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .env("npm_config_cache", prefix.with_file_name("cache"))
            .env("npm_config_registry", "http://127.0.0.1:1/")
            .args(["link", "--prefix"])
            .arg(&prefix)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
    };
    run(&lib, &["--dry-run"], true);
    assert!(!prefix.exists());
    run(&lib, &[], true);
    // npm/cli 7acc3775 test/lib/commands/link.js "link global linked pkg
    // to local nm when using args". Consume nopt operands before lookup.
    run(&app, &["--dry-run", "true", "@org/tool"], true);
    assert!(!app.join("node_modules").exists());
    let args = [
        "--dry-run",
        "false",
        "--install-links",
        "true",
        "--ignore-scripts",
        "true",
        "@org/tool",
    ];
    run(&app, &args, true);
    let hidden = app.join("node_modules/.package-lock.json");
    let first: serde_json::Value = serde_json::from_slice(&fs::read(&hidden).unwrap()).unwrap();
    assert_eq!(
        first["packages"]["node_modules/@org/tool"]["resolved"],
        "../lib"
    );
    assert_eq!(first["packages"]["../lib"]["name"], "@org/tool");
    assert!(first["packages"].get("").is_none());
    run(&app, &["@org/tool"], true);
    assert_eq!(
        app.join("node_modules/@org/tool").canonicalize().unwrap(),
        lib.canonicalize().unwrap()
    );
    assert!(app.join("node_modules/.bin/tool").is_file());
    assert_eq!(fs::read_to_string(app.join("package.json")).unwrap(), "{}");
    assert!(!app.join("package-lock.json").exists());
    fs::create_dir_all(prefix.join(if cfg!(windows) {
        "node_modules/existing"
    } else {
        "lib/node_modules/existing"
    }))
    .unwrap();
    run(&lib, &["--offline", "missing"], false);
}

#[test]
fn global_tarball_install_preserves_existing_prefix_and_local_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let prefix = root.join("prefix");
    let manifest = r#"{"name":"tool","version":"1.0.0","bin":{"example":"tool.js"}}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    fs::write(root.join("tool.js"), "#!/usr/bin/env node\n").unwrap();
    let run = |args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    run(&["pack", "--ignore-scripts"], true);
    let global = |dry: bool, ok: bool| {
        let mut args = vec![
            "-g",
            "--prefix",
            prefix.to_str().unwrap(),
            "i",
            "./tool-1.0.0.tgz",
            "--ignore-scripts",
            "--offline",
        ];
        if dry {
            args.push("--dry-run");
        }
        run(&args, ok)
    };
    global(true, true);
    assert!(!prefix.exists());
    let bin = prefix.join(if cfg!(windows) {
        "example"
    } else {
        "bin/example"
    });
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "unrelated").unwrap();
    global(false, false);
    assert_eq!(fs::read_to_string(&bin).unwrap(), "unrelated");
    fs::remove_file(&bin).unwrap();
    global(false, true);
    let target = prefix.join(if cfg!(windows) {
        "node_modules/tool"
    } else {
        "lib/node_modules/tool"
    });
    assert!(target.join("tool.js").is_file());
    assert!(bin.is_file());
    // npm 12.2.3 replaces an installed package even when the archive
    // version is unchanged. A preview must leave its files alone.
    fs::write(target.join("marker"), "keep").unwrap();
    assert!(global(true, true).contains("changed 1 package"));
    assert!(target.join("marker").exists());
    assert!(global(false, true).contains("changed 1 package"));
    assert!(!target.join("marker").exists());
    assert!(bin.is_file());
    let remove = |dry: bool| {
        let mut args = vec!["rm", "-g", "tool", "--prefix", prefix.to_str().unwrap()];
        if dry {
            args.push("--dry-run");
        }
        run(&args, true);
    };
    remove(true);
    assert!(bin.is_file() && target.is_dir());
    remove(false);
    assert!(!bin.try_exists().unwrap() && !bin.is_symlink() && !target.exists());
    remove(false);
    global(false, true);
    fs::remove_file(&bin).unwrap();
    fs::write(&bin, "other program").unwrap();
    fs::write(target.join("marker"), "keep").unwrap();
    global(false, false);
    assert_eq!(fs::read_to_string(&bin).unwrap(), "other program");
    assert!(target.join("marker").exists());
    remove(false);
    assert_eq!(fs::read_to_string(&bin).unwrap(), "other program");
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest
    );
}

// npm/cli test/lib/commands/update.js, "update --global".
// Exercise prefix selection through the filesystem instead of a mocked Arborist.
#[test]
fn update_global_uses_selected_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("global");
    let modules = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["update", "--global", "--prefix"])
            .arg(&prefix)
            .args(["--offline", "--json", "--cache"])
            .arg(dir.path().join("cache"))
            .output()
            .unwrap()
    };
    let out = run();
    assert!(out.status.success(), "{out:?}");
    assert!(!modules.exists());
    for part in [".staging/tool", ".hidden", "alias"] {
        let path = modules.join(part);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            r#"{"name":"real","version":"1.0.0"}"#,
        )
        .unwrap();
    }
    let out = run();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["changed"],
        0
    );
    let scoped = modules.join("@org/tool");
    fs::create_dir_all(&scoped).unwrap();
    fs::write(
        scoped.join("package.json"),
        r#"{"name":"@org/tool","version":"1.0.0"}"#,
    )
    .unwrap();
    let out = run();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ENOTCACHED"),
        "{out:?}"
    );
}

#[test]
fn update_depth_warns_without_limiting_updates() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    for (flags, warn) in [
        (vec!["--depth", "1"], true),
        (vec!["--depth=1"], true),
        (vec!["--depth=0"], false),
        (vec![], false),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["update", "--dry-run", "--ignore-scripts", "--offline"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr)
                .contains("The --depth option no longer has any effect"),
            warn,
            "{out:?}"
        );
    }
}

#[test]
fn global_lock_only() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("global");
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    for flag in [
        Some("--package-lock-only"),
        Some("--package-lock-only=true"),
        None,
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env(
                "npm_config_package_lock_only",
                if flag.is_none() { "true" } else { "false" },
            )
            .args(["install", "-g", "--prefix"])
            .arg(&prefix)
            .args(["abbrev@1.1.1", "--offline", "--ignore-scripts"])
            .args(flag)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("ESHRINKWRAPGLOBAL"),
            "{out:?}"
        );
        assert!(!prefix.exists());
        assert!(!dir.path().join("package-lock.json").exists());
    }
}

#[test]
fn link_resolves_final_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("my-project");
    let package = tmp.path().join("linked-pkg");
    let prefix = tmp.path().join("global-prefix");
    let modules = prefix.join(if cfg!(windows) {
        "node_modules"
    } else {
        "lib/node_modules"
    });
    fs::create_dir_all(&modules).unwrap();
    fs::create_dir(&project).unwrap();
    fs::create_dir(&package).unwrap();
    fs::write(project.join("package.json"), "{}").unwrap();
    let manifest = r#"{"name":"a","version":"1.0.0"}"#;
    fs::write(package.join("package.json"), manifest).unwrap();
    let global = modules.join("a");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../../../linked-pkg", &global).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(r"..\..\linked-pkg", &global).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&project)
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .args([
            "link",
            "--offline",
            "--ignore-scripts",
            "--save",
            "--prefix",
        ])
        .arg(&prefix)
        .arg("a")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let local = project.join("node_modules/a");
    assert!(local.is_symlink());
    // The saved link must survive removal of the global registration.
    fs::rename(&global, modules.join("old-a")).unwrap();
    let destination = package.canonicalize().unwrap();
    assert_eq!(local.canonicalize().unwrap(), destination);
    let saved = fs::read_to_string(local.join("package.json")).unwrap();
    assert_eq!(saved, manifest);
    let bytes = fs::read(project.join("package.json")).unwrap();
    let root: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(root["dependencies"]["a"], "file:../linked-pkg");
    let public = project.join("package-lock.json");
    let lock: serde_json::Value = serde_json::from_slice(&fs::read(public).unwrap()).unwrap();
    assert_eq!(lock["name"], "my-project");
    assert!(lock["packages"][""].get("name").is_none());
}

// npm/cli 7acc3775 test/lib/commands/link.js "should not save link to
// package file" and lib/commands/link.js Link.linkInstall save selection.
#[test]
fn link_saves_only_on_explicit_opt_in_or_a_selected_save_type() {
    type Case<'a> = (&'a str, &'a [&'a str], Option<&'a str>);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lib = root.join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    let cases: &[Case<'_>] = &[
        ("", &["--save-dev", "--no-save"], Some("devDependencies")),
        ("", &["--no-save", "-D"], Some("devDependencies")),
        ("", &["--save-dev", "false"], None),
        ("save=true", &[], Some("dependencies")),
        ("save=true", &["--no-save"], None),
        ("save-peer=true", &[], Some("peerDependencies")),
        ("", &["--save-optional"], Some("optionalDependencies")),
        ("save-dev=true", &["--save-dev=false"], None),
        ("", &["-E", "-B"], None),
        ("", &["--save-exact", "--save"], Some("dependencies")),
        ("", &["--save-bundle", "-S"], Some("dependencies")),
        ("", &["--save-dev=../lib"], Some("devDependencies")),
    ];
    for (i, &(rc, args, section)) in cases.iter().enumerate() {
        let app = root.join(format!("app{i}"));
        fs::create_dir(&app).unwrap();
        let manifest = r#"{"name":"app","version":"1.0.0"}"#;
        fs::write(app.join("package.json"), manifest).unwrap();
        fs::write(app.join(".npmrc"), rc).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["link", "--offline", "--prefix"])
            .arg(root.join(format!("prefix{i}")))
            .args(args);
        if !args.contains(&"--save-dev=../lib") {
            cmd.args(["--", "../lib"]);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{rc} {args:?} {out:?}");
        assert_eq!(
            app.join("node_modules/lib").canonicalize().unwrap(),
            lib.canonicalize().unwrap()
        );
        let raw = fs::read_to_string(app.join("package.json")).unwrap();
        // npm/cli 7acc3775 lib/commands/link.js Link.linkInstall and
        // workspaces/arborist/lib/arborist/reify.js saveIdealTree.
        let public = app.join("package-lock.json");
        assert_eq!(public.is_file(), section.is_some(), "{args:?}");
        if let Some(section) = section {
            let lock: serde_json::Value =
                serde_json::from_slice(&fs::read(public).unwrap()).unwrap();
            let hidden = app.join("node_modules/.package-lock.json");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = |path: &std::path::Path| {
                    fs::metadata(path).unwrap().permissions().mode() & 0o777
                };
                let expected = mode(&app.join(".npmrc"));
                assert_eq!(mode(&app.join("package-lock.json")), expected);
                assert_eq!(mode(&hidden), expected);
            }
            let hidden: serde_json::Value =
                serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert_eq!(lock["name"], "app");
            assert_eq!(lock["version"], "1.0.0");
            assert_eq!(lock["lockfileVersion"], 3);
            let packages = &lock["packages"];
            assert_eq!(packages[""][section]["lib"], "file:../lib");
            assert_eq!(packages["../lib"]["version"], "1.0.0");
            assert_eq!(
                packages["node_modules/lib"],
                serde_json::json!({"resolved":"../lib","link":true})
            );
            for key in ["../lib", "node_modules/lib"] {
                assert_eq!(hidden["packages"][key], packages[key]);
            }
            assert!(hidden["packages"].get("").is_none());
            if section == "optionalDependencies" {
                assert_eq!(packages[""]["dependencies"]["lib"], "file:../lib");
                assert_eq!(packages["../lib"]["optional"], true);
            }
            let pkg: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(pkg[section]["lib"], "file:../lib", "{args:?} {pkg}");
            if args.contains(&"--save-bundle") {
                assert_eq!(pkg["bundleDependencies"], serde_json::json!(["lib"]));
            }
        } else {
            assert_eq!(raw, manifest, "{rc} {args:?}");
            let hidden = app.join("node_modules/.package-lock.json");
            let lock: serde_json::Value =
                serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert!(lock.get("name").is_none());
            assert!(lock.get("version").is_none());
            assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "../lib");
            let prior = r#"{"name":"prior","version":"2.0.0","lockfileVersion":3,"packages":{}}"#;
            fs::write(&public, prior).unwrap();
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{rc} {args:?} {out:?}");
            assert_eq!(fs::read_to_string(public).unwrap(), prior);
            let hidden = app.join("node_modules/.package-lock.json");
            let lock: serde_json::Value =
                serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
            assert_eq!(lock["name"], "prior");
            assert_eq!(lock["version"], "2.0.0");
        }
    }
}

#[test]
fn link_rejects_conflicting_save_types_before_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["link", "--offline", "--prefix"])
        .arg(&prefix)
        .args(["-D", "--save-prod=false"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    let message = "--save-prod cannot be provided when using --save-dev";
    assert!(err.contains(message), "{err}");
    assert!(!prefix.exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 lib/npm.js checkDevEngines precedes both Link.linkPkg
// and Link.linkInstall. A configured store is not the local prefix.
#[test]
fn link_checks_developer_engines_before_placing_or_saving_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let lib = root.join("lib");
    let prefix = root.join("global");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(lib.join("package.json"), r#"{"name":"lib"}"#).unwrap();
    let manifest = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(app.join("package.json"), manifest).unwrap();
    let link = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    for args in [&[][..], &["--dry-run"], &["--save", "../lib"]] {
        let out = link(args);
        assert!(!out.status.success(), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("EBADDEVENGINES"), "{err}");
        assert!(!prefix.exists());
        assert!(!app.join("node_modules").exists());
        let saved = fs::read_to_string(app.join("package.json")).unwrap();
        assert_eq!(saved, manifest);
    }
    let out = link(&["--force", "--dry-run"]);
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("warn EBADDEVENGINES"), "{err}");
    assert!(!prefix.exists());

    fs::create_dir(&prefix).unwrap();
    fs::write(prefix.join("package.json"), manifest).unwrap();
    fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let out = link(&["--prefix", prefix.to_str().unwrap()]);
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("EBADDEVENGINES"), "{err}");
    assert!(!prefix.join("node_modules").exists());
    assert!(!prefix.join("lib/node_modules").exists());
}

// npm/cli 7acc3775 test/lib/commands/update.js "update --depth=<number>".
// proc-log applies the update heading to both lines of the RFC notice.
#[test]
fn update_depth_colors_each_warning_line_when_forced() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["update", "--dry-run", "--offline", "--ignore-scripts"])
        .args(["--depth=1", "--color=always", "--loglevel=warn"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94mupdate\x1b[39m";
    assert_eq!(err.matches(prefix).count(), 2, "{err}");
    let lines = format!("See RFC0019.\n{prefix} https://github.com/npm/rfcs/");
    assert!(err.contains(&lines), "{err}");
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/link.js "link ws to globalDir when
// workspace specified and no args", extended to configured filters.
#[test]
fn link_registers_configured_workspace_paths_without_the_owner() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("project");
    fs::create_dir(&root).unwrap();
    let manifest = r#"{"name":"app","workspaces":["a","b"]}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    for name in ["a", "b"] {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        let pkg = serde_json::json!({"name":name,"version":"1.0.0"});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let check = |id: &str, rc: &str, args: &[&str], expected: &[&str]| {
        fs::write(root.join(".npmrc"), rc).unwrap();
        let prefix = home.join(id);
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap();
        if expected.is_empty() {
            assert!(!out.status.success(), "{id} {out:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("No workspaces found"), "{err}");
            assert!(!prefix.exists());
            return;
        }
        assert!(out.status.success(), "{id} {out:?}");
        let modules = if cfg!(windows) {
            prefix.join("node_modules")
        } else {
            prefix.join("lib/node_modules")
        };
        for name in ["a", "b", "app"] {
            let link = modules.join(name);
            assert_eq!(link.exists(), expected.contains(&name), "{id} {name}");
            if expected.contains(&name) {
                let target = root.join(name).canonicalize().unwrap();
                assert_eq!(link.canonicalize().unwrap(), target);
            }
        }
    };
    check("filter", "workspace[]=b", &[], &["b"]);
    check("cli", "workspace[]=b", &["-w", "a"], &["a"]);
    check("all", "workspaces=true", &[], &["a", "b"]);
    check("missing", "workspace[]=missing", &[], &[]);
    check(
        "include",
        "workspace[]=b",
        &["--include-workspace-root", "--dry-run=false"],
        &["b"],
    );
    let saved = fs::read_to_string(root.join("package.json")).unwrap();
    assert_eq!(saved, manifest);
}

// npm/cli 7acc3775 lib/commands/link.js linkInstall reifies the global
// tree only for missing requests. Only that branch hits ESHRINKWRAPGLOBAL.
#[test]
fn link_lock_only_never_registers_or_places_a_package() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let root = home.join("app");
    let lib = home.join("lib");
    let prefix = home.join("global");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(lib.join("package.json"), r#"{"name":"lib"}"#).unwrap();
    let link = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    for target in [&[][..], &["missing"], &["../lib"]] {
        let mut args = vec!["--package-lock-only"];
        args.extend_from_slice(target);
        let out = link(&args);
        assert!(!out.status.success(), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("ESHRINKWRAPGLOBAL"), "{err}");
        assert!(!prefix.exists());
    }
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    fs::create_dir_all(modules.join("lib")).unwrap();
    fs::copy(lib.join("package.json"), modules.join("lib/package.json")).unwrap();
    let out = link(&["--package-lock-only", "true", "lib"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
    let out = link(&["--package-lock-only", "--save", "lib"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!root.join("node_modules").exists());
    let public = root.join("package-lock.json");
    let saved = fs::read(&public).unwrap();
    let lock: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(lock["packages"]["node_modules/lib"]["link"], true);
    fs::remove_file(public).unwrap();
    let out = link(&["--no-package-lock", "--save", "lib"]);
    assert!(out.status.success(), "{out:?}");
    assert!(root.join("node_modules/lib/package.json").is_file());
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 lib/commands/link.js adds file: requests for both bare
// registrations and already installed globals. build-ideal-tree.js applies
// allowDirectory to those requests before placing the resulting links.
#[test]
fn directory_policy_applies_to_both_link_phases() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let app = home.join("app");
    let lib = home.join("lib");
    let prefix = home.join("store");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    let manifest = r#"{"name":"app","version":"1.0.0"}"#;
    fs::write(app.join("package.json"), manifest).unwrap();
    fs::write(lib.join("package.json"), r#"{"name":"lib"}"#).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .env("npm_config_cache", home.join("cache"))
            .env("npm_config_registry", "https://registry.invalid/")
            .args(args)
            .output()
            .unwrap()
    };
    // nopt also binds these settings before the link alias. Neither
    // option operand is a command or a registry request.
    let out = run(&[
        "--color",
        "always",
        "--allow-directory",
        "none",
        "ln",
        "--offline",
        "../lib",
    ]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EALLOWDIRECTORY"));
    assert!(!prefix.exists());
    let link = |args: &[&str]| {
        let mut argv = vec!["link", "--offline", "--ignore-scripts"];
        argv.extend_from_slice(args);
        run(&argv)
    };
    for args in [
        &["--allow-directory=none"][..],
        &["--allow-directory", "none", "../lib"],
    ] {
        let out = link(args);
        assert!(!out.status.success(), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("EALLOWDIRECTORY"), "{err}");
        assert!(!prefix.exists());
    }
    fs::write(app.join(".npmrc"), "allow-directory=none\n").unwrap();
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    fs::create_dir_all(modules.join("lib")).unwrap();
    let installed = modules.join("lib/package.json");
    let original = r#"{"name":"lib","version":"1.0.0"}"#;
    fs::write(&installed, original).unwrap();
    for (name, code) in [("lib", "EALLOWDIRECTORY"), ("missing", "ENOTCACHED")] {
        let out = link(&["--save", name]);
        assert!(!out.status.success(), "{name} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(code), "{err}");
        assert!(!app.join("node_modules").exists());
        let saved = fs::read_to_string(app.join("package.json")).unwrap();
        assert_eq!(saved, manifest);
    }
    // npm/cli 7acc3775 lib/commands/link.js params. Restrictions on
    // archives, git and remote URLs do not prohibit a local directory.
    let out = run(&[
        "--allow-file",
        "none",
        "--allow-remote",
        "none",
        "ln",
        "--offline",
        "--ignore-scripts",
        "--allow-git",
        "none",
        "--allow-directory=root",
        "lib",
    ]);
    assert!(out.status.success(), "{out:?}");
    assert!(app.join("node_modules/lib/package.json").is_file());
    assert_eq!(fs::read_to_string(installed).unwrap(), original);
}

// npm/cli 7acc3775 lib/commands/link.js uses prune:false when reifying
// the local prefix. Exercise that behavior and mod's transaction guarantees.
#[test]
fn link_save_retains_other_resolutions_and_rolls_back_on_hidden_lock_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    let prefix = home.join("global");
    let local = project.join("node_modules");
    let manifest = project.join("package.json");
    let public = project.join("package-lock.json");
    let hidden = local.join(".package-lock.json");
    let source = home.join("lib");
    let old = r#"{"name":"app","dependencies":{"other":"^1"}}"#;
    let lock = r#"{
        "lockfileVersion":3,"custom":"keep","packages":{
            "":{"name":"app","dependencies":{"other":"^1"},"custom":7},
            "node_modules/other":{"version":"1.2.0","integrity":"sha512-value","custom":8}
        }
    }"#;
    fs::create_dir_all(&hidden).unwrap();
    fs::create_dir_all(local.join("other")).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(&manifest, old).unwrap();
    fs::write(&public, lock).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&public, fs::Permissions::from_mode(0o640)).unwrap();
    }
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"2.0.0","license":"MIT","funding":"https://example.org",
            "dependencies":{"x":"^1"},"devDependencies":{"foo":"^1"},
            "peerDependencies":{"bar":"^2"},"peerDependenciesMeta":{"bar":{"optional":true}}}"#,
    )
    .unwrap();
    fs::write(
        local.join("other/package.json"),
        r#"{"name":"other","version":"1.2.0"}"#,
    )
    .unwrap();
    let link = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts", "--save", "../lib"])
            .output()
            .unwrap()
    };
    let out = link();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCK"));
    assert_eq!(fs::read_to_string(&manifest).unwrap(), old);
    assert_eq!(fs::read_to_string(&public).unwrap(), lock);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            public.metadata().unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    assert!(hidden.is_dir());
    assert!(local.join("lib").symlink_metadata().is_err());
    let global = if cfg!(windows) {
        prefix.join("node_modules/lib")
    } else {
        prefix.join("lib/node_modules/lib")
    };
    assert!(global.symlink_metadata().is_err());
    fs::remove_dir(&hidden).unwrap();
    let mut before: serde_json::Value = serde_json::from_str(lock).unwrap();
    before["packages"].as_object_mut().unwrap().remove("");
    fs::write(&hidden, before.to_string()).unwrap();
    let out = link();
    assert!(out.status.success(), "{out:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            public.metadata().unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    for path in [&public, &hidden] {
        let after: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let packages = &after["packages"];
        assert_eq!(after["custom"], "keep");
        assert_eq!(
            packages["node_modules/other"],
            before["packages"]["node_modules/other"]
        );
        assert_eq!(packages["node_modules/lib"]["resolved"], "../lib");
        assert_eq!(packages["../lib"]["version"], "2.0.0");
        assert_eq!(packages["../lib"]["license"], "MIT");
        assert_eq!(packages["../lib"]["dependencies"]["x"], "^1");
        assert_eq!(packages["../lib"]["devDependencies"]["foo"], "^1");
        assert_eq!(packages["../lib"]["peerDependencies"]["bar"], "^2");
        let peer = &packages["../lib"]["peerDependenciesMeta"]["bar"];
        assert_eq!(peer["optional"], true);
        assert_eq!(packages["../lib"]["funding"]["url"], "https://example.org");
        if path == &public {
            assert_eq!(packages[""]["custom"], 7);
            assert_eq!(packages[""]["dependencies"]["other"], "^1");
            assert_eq!(packages[""]["dependencies"]["lib"], "file:../lib");
        } else {
            assert!(packages.get("").is_none());
        }
    }

    // A replay reuses the same symlink but refreshes its target metadata.
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"3.0.0"}"#,
    )
    .unwrap();
    let replay = link();
    assert!(replay.status.success(), "{replay:?}");
    let stdout = String::from_utf8(replay.stdout).unwrap();
    assert!(stdout.starts_with("\nup to date in "), "{stdout}");
    for path in [&public, &hidden] {
        let after: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(after["custom"], "keep");
        let target = &after["packages"]["../lib"];
        assert_eq!(target["version"], "3.0.0");
        assert!(target.get("license").is_none());
        assert!(target.get("funding").is_none());
        assert!(target.get("dependencies").is_none());
        assert!(target.get("devDependencies").is_none());
        assert!(target.get("peerDependencies").is_none());
        assert!(target.get("peerDependenciesMeta").is_none());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/shrinkwrap.js commit and
// #buildLegacyLockfile. The hidden lock always uses the modern table.
#[test]
fn link_legacy_public_versions_keep_the_hidden_package_table() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("lib");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    for version in [1, 2] {
        let project = home.join(format!("app{version}"));
        fs::create_dir(&project).unwrap();
        fs::write(project.join("package.json"), r#"{"name":"app"}"#).unwrap();
        let public = project.join("package-lock.json");
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join(format!("global{version}")))
            .args(["link", "--offline", "--ignore-scripts", "-D", "../lib"]);
        if version == 1 {
            link.args(["--lockfile-version", "1"]);
        } else {
            let lock = r#"{"lockfileVersion":2,"packages":{},
                "dependencies":{"other":{"version":"1.2.0"}}}"#;
            fs::write(&public, lock).unwrap();
        }
        let out = link.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let lock: serde_json::Value = serde_json::from_slice(&fs::read(public).unwrap()).unwrap();
        assert_eq!(lock["lockfileVersion"], version);
        assert_eq!(
            lock["dependencies"]["lib"],
            serde_json::json!({"version":"file:../lib"})
        );
        if version == 1 {
            assert!(lock.get("packages").is_none());
        } else {
            assert_eq!(lock["dependencies"]["other"]["version"], "1.2.0");
            assert_eq!(lock["packages"]["../lib"]["dev"], true);
        }
        let hidden = project.join("node_modules/.package-lock.json");
        let lock: serde_json::Value = serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
        assert_eq!(lock["lockfileVersion"], 3);
        assert!(lock.get("dependencies").is_none());
        assert_eq!(lock["packages"]["../lib"]["dev"], true);
    }
}

// npm/cli 7acc3775 test/lib/commands/link.js "link --workspace --save
// targets the workspace manifest, not the root". Check both lock views.
#[test]
fn link_only_saves_selected_workspaces_but_keeps_all_public_members() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("project");
    let root = r#"{"name":"project","workspaces":["packages/*"]}"#;
    for name in ["x", "y"] {
        let member = project.join("packages").join(name);
        fs::create_dir_all(&member).unwrap();
        let pkg = serde_json::json!({"name":name,"version":"1.0.0"});
        fs::write(member.join("package.json"), pkg.to_string()).unwrap();
    }
    fs::write(project.join("package.json"), root).unwrap();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&project)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", home.join("store"))
        .args(["link", "--offline", "--save", "-w", "x", "../lib"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let read = |path: &str| -> serde_json::Value {
        serde_json::from_slice(&fs::read(project.join(path)).unwrap()).unwrap()
    };
    let saved = read("packages/x/package.json");
    assert_eq!(saved["dependencies"]["lib"], "file:../../../lib");
    assert!(
        read("packages/y/package.json")
            .get("dependencies")
            .is_none()
    );
    assert!(read("package.json").get("dependencies").is_none());
    let public = read("package-lock.json");
    let hidden = read("node_modules/.package-lock.json");
    for lock in [&public, &hidden] {
        let packages = &lock["packages"];
        assert_eq!(packages["node_modules/lib"]["resolved"], "../lib");
        assert_eq!(packages["node_modules/x"]["resolved"], "packages/x");
        assert_eq!(
            packages["packages/x"]["dependencies"],
            saved["dependencies"]
        );
    }
    assert_eq!(public["packages"]["packages/y"]["version"], "1.0.0");
    assert_eq!(
        public["packages"]["node_modules/y"]["resolved"],
        "packages/y"
    );
    assert!(hidden["packages"].get("packages/y").is_none());
    assert!(hidden["packages"].get("node_modules/y").is_none());
    assert!(!project.join("node_modules/y").exists());
}

// npm/cli 7acc3775 lib/commands/link.js reifies with prune:false. With
// no existing lock, both views must retain even extraneous installations.
#[test]
fn link_new_locks_retain_installed_and_extraneous_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    let local = project.join("node_modules");
    let source = home.join("lib");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(local.join("other")).unwrap();
    fs::create_dir_all(local.join("untracked")).unwrap();
    fs::write(
        project.join("package.json"),
        r#"{"name":"app","dependencies":{"other":"^1"}}"#,
    )
    .unwrap();
    fs::write(
        local.join("other/package.json"),
        r#"{"name":"other","version":"1.0.0","license":"ISC","funding":"https://other.test"}"#,
    )
    .unwrap();
    fs::write(
        local.join("untracked/package.json"),
        r#"{"name":"untracked","version":"2.0.0","funding":"https://extra.test"}"#,
    )
    .unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","funding":"https://lib.test"}"#,
    )
    .unwrap();
    let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
    link.current_dir(&project)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", home.join("store"))
        .args(["link", "--offline", "--save", "../lib", "--json", "--fund"]);
    // npm/cli 7acc3775 lib/utils/reify-output.js counts reachable packages
    // even when the replay adds nothing. Extraneous packages never count.
    for added in [1, 0] {
        let out = link.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], added);
        assert_eq!(report["funding"], 2);
    }
    let out = link.arg("--no-fund").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["funding"], 0);
    for path in ["package-lock.json", "node_modules/.package-lock.json"] {
        let bytes = fs::read(project.join(path)).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let packages = &lock["packages"];
        assert_eq!(packages["node_modules/lib"]["resolved"], "../lib");
        assert_eq!(packages["node_modules/other"]["license"], "ISC");
        assert!(packages["node_modules/other"].get("extraneous").is_none());
        assert_eq!(packages["node_modules/untracked"]["version"], "2.0.0");
        assert_eq!(packages["node_modules/untracked"]["extraneous"], true);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js saves
// the public lock with formatPackageLock and the hidden lock separately.
#[test]
fn link_compact_shrinkwrap_and_hidden_header_follow_separate_options() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    fs::create_dir(&project).unwrap();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(project.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let public = project.join("package-lock.json");
    let shrink = project.join("npm-shrinkwrap.json");
    let hidden = project.join("node_modules/.package-lock.json");
    fs::write(&public, "untouched").unwrap();
    fs::write(&shrink, r#"{"lockfileVersion":3,"packages":{}}"#).unwrap();
    let link = |flag: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--save", flag, "../lib"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    link("--no-format-package-lock");
    let compact = fs::read_to_string(&shrink).unwrap();
    assert!(!compact.contains('\n'));
    let lock: serde_json::Value = serde_json::from_str(&compact).unwrap();
    assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "../lib");
    let text = fs::read_to_string(&hidden).unwrap();
    assert!(text.contains("\n  \"name\": \"app\""));
    assert!(text.ends_with('\n'));
    link("--no-package-lock");
    assert_eq!(fs::read_to_string(&public).unwrap(), "untouched");
    assert_eq!(fs::read_to_string(&shrink).unwrap(), compact);
    let lock: serde_json::Value = serde_json::from_slice(&fs::read(hidden).unwrap()).unwrap();
    assert!(lock.get("name").is_none());
    assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "../lib");
}

// npm/cli 7acc3775 Link.linkInstall calls reifyFinish only on the local
// tree. lib/utils/reify-output.js reports the diff, including empty replays.
#[test]
fn link_reports_the_local_addition_once_and_an_empty_diff_on_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let lib = home.join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.2.3"}"#,
    )
    .unwrap();
    for json in [false, true] {
        let app = home.join(format!("app-{json}"));
        fs::create_dir(&app).unwrap();
        fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join(format!("global-{json}")))
            .args(["link", "--offline", "--ignore-scripts", "--save", "../lib"]);
        if json {
            link.arg("--json");
        }
        for first in [true, false] {
            let out = link.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let text = String::from_utf8(out.stdout).unwrap();
            if json {
                let mut report: serde_json::Value = serde_json::from_str(&text).unwrap();
                let mut expected = serde_json::json!({
                    "add":[],"added":0,"audited":0,"change":[],"changed":0,
                    "funding":0,"remove":[],"removed":0
                });
                if first {
                    let path = std::path::Path::new(report["add"][0]["path"].as_str().unwrap());
                    assert!(path.ends_with("node_modules/lib"));
                    assert_eq!(path.canonicalize().unwrap(), lib.canonicalize().unwrap());
                    report["add"][0].as_object_mut().unwrap().remove("path");
                    expected["add"] = serde_json::json!([{"name":"lib","version":"1.2.3"}]);
                    expected["added"] = 1.into();
                }
                assert_eq!(report, expected);
            } else {
                let prefix = if first {
                    "\nadded 1 package in "
                } else {
                    "\nup to date in "
                };
                let duration = text.strip_prefix(prefix).unwrap();
                assert!(duration.trim_end().ends_with('s'), "{text}");
                assert_eq!(duration.lines().count(), 1);
            }
        }
        // npm/cli 7acc3775 add-rm-pkg-deps.js emits an idealTree
        // warning when a saved dependency changes sections on replay.
        if json {
            link.arg("--loglevel=error");
        }
        let moved = link.arg("--save-dev").output().unwrap();
        assert!(moved.status.success(), "{moved:?}");
        let stderr = String::from_utf8_lossy(&moved.stderr);
        let warning = "idealTree Removing dependencies.lib in favor of devDependencies.lib";
        assert_eq!(stderr.contains(warning), !json, "{stderr}");
        let bytes = fs::read(app.join("package-lock.json")).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(lock["packages"][""].get("dependencies").is_none());
        assert_eq!(lock["packages"]["../lib"]["dev"], true);
        let silent = link.arg("--silent").output().unwrap();
        assert!(silent.status.success(), "{silent:?}");
        assert!(silent.stdout.is_empty(), "{silent:?}");
    }
}

// npm/cli 7acc3775 lib/commands/link.js Link.linkInstall reifies missing
// registrations before resolving local file: requests from globalTop.
#[test]
fn dry_run_needs_a_real_global_registration_for_directory_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let app = home.join("app");
    let source = home.join("lib");
    let prefix = home.join("store");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"1.2.3","funding":"https://example.org"}"#,
    )
    .unwrap();
    let run = |dir: &std::path::Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    let missing = run(&app, &["--dry-run", "../lib"]);
    assert!(!missing.status.success(), "{missing:?}");
    let err = String::from_utf8_lossy(&missing.stderr);
    assert!(err.contains("ENOENT") && err.contains("lstat"), "{err}");
    assert!(!prefix.exists());
    assert!(!app.join("node_modules").exists());

    // With globalTop already present, the local phase reaches the
    // unregistered package and reports its missing manifest instead.
    let base = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    fs::create_dir_all(&base).unwrap();
    let out = run(&app, &["--dry-run", "--json", "../lib"]);
    assert!(!out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    let summary = report["error"]["summary"].as_str().unwrap();
    let summary = summary.replace('\\', "/");
    assert!(summary.contains("node_modules/lib/package.json"));
    assert!(!base.join("node_modules").exists());
    assert!(!app.join("node_modules").exists());

    let registered = run(&source, &[]);
    assert!(registered.status.success(), "{registered:?}");
    let out = run(&app, &["--dry-run", "--save", "../lib"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("add lib 1.2.3\n\nadded 1 package in "));
    assert!(!app.join("node_modules").exists());
    assert!(!app.join("package-lock.json").exists());
    let manifest = fs::read_to_string(app.join("package.json")).unwrap();
    assert_eq!(manifest, r#"{"name":"app"}"#);

    // reify-output.js shows action labels for --long and counts funding
    // from the installed tree even when the second diff is empty.
    let out = run(&app, &["--long", "--color", "always", "--fund", "../lib"]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("\x1b[32madd\x1b[39m lib 1.2.3\n"));
    assert!(stdout.contains("1 package is looking for funding"));
    for (flag, expected) in [("--fund", 1), ("--no-fund", 0)] {
        let out = run(&app, &["--json", "--quiet", flag, "../lib"]);
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 0);
        assert_eq!(report["funding"], expected);
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/shrinkwrap.js load upgrades
// v1 on write. Keep prior resolutions while adding the new local request.
#[test]
fn link_upgrades_its_own_legacy_sibling_without_trusting_other_external_specs() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    fs::create_dir(&project).unwrap();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(project.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let path = project.join("package-lock.json");
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "--save", "../lib"])
            .args(extra)
            .output()
            .unwrap()
    };
    let out = run(&["--lockfile-version=1"]);
    assert!(out.status.success(), "{out:?}");
    let raw = fs::read(&path).unwrap();
    let mut old: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(old["dependencies"]["lib"]["version"], "file:../lib");
    old["dependencies"]["lib"]["version"] = "file:../other".into();
    let modified = old.to_string();
    fs::write(&path, &modified).unwrap();
    let out = run(&[]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCATION"));
    assert_eq!(fs::read_to_string(&path).unwrap(), modified);
    fs::write(&path, raw).unwrap();
    let out = run(&[]);
    assert!(out.status.success(), "{out:?}");
    let lock: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(lock["lockfileVersion"], 3);
    assert!(lock.get("dependencies").is_none());
    let packages = &lock["packages"];
    assert_eq!(packages["node_modules/lib"]["resolved"], "../lib");
    assert_eq!(packages["../lib"]["version"], "1.0.0");
    assert_eq!(packages[""]["dependencies"]["lib"], "file:../lib");
}

#[test]
fn link_upgrades_legacy_resolutions_before_recording_the_new_source() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    fs::create_dir(&project).unwrap();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        project.join("package.json"),
        r#"{"name":"app","dependencies":{"other":"^1"}}"#,
    )
    .unwrap();
    let path = project.join("package-lock.json");
    let legacy = serde_json::json!({
        "name":"app","lockfileVersion":1,"requires":true,"custom":"keep",
        "dependencies":{"other":{
            "version":"1.2.0","integrity":"sha512-value",
            "resolved":"https://registry.npmjs.org/other/-/other-1.2.0.tgz"
        }}
    });
    fs::write(&path, legacy.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&project)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", home.join("store"))
        .args(["link", "--offline", "--ignore-scripts", "--save", "../lib"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let lock: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(lock["lockfileVersion"], 3);
    assert_eq!(lock["custom"], "keep");
    assert!(lock.get("dependencies").is_none());
    let packages = &lock["packages"];
    let other = &packages["node_modules/other"];
    assert_eq!(
        other["resolved"],
        legacy["dependencies"]["other"]["resolved"]
    );
    assert_eq!(other["integrity"], "sha512-value");
    assert_eq!(packages[""]["dependencies"]["other"], "^1");
    assert_eq!(packages["node_modules/lib"]["resolved"], "../lib");
}

// npm/cli 7acc3775 Link.linkInstall reifies global and local trees
// separately. Arborist applies omit to disk while saving the ideal tree.
#[test]
fn omitted_links_still_register_globally_and_save_the_public_edge() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("lib");
    fs::create_dir(&source).unwrap();
    // workspaces/config/lib/definitions/definitions.js buildOmitList
    // applies legacy selectors before the explicit include list.
    type Case<'a> = (&'a str, bool, &'a [&'a str]);
    let cases: &[Case<'_>] = &[
        ("dev", true, &["--omit", "dev"]),
        ("optional", true, &["--omit", "optional"]),
        ("peer", true, &["--omit", "peer"]),
        ("dev", false, &["--omit", "dev"]),
        ("dev", true, &["--production", "--no-progress", "-p"]),
        ("dev", true, &["--only", "prod"]),
        ("optional", true, &["--no-optional", "--no-unicode"]),
    ];
    for (index, &(class, versioned, flags)) in cases.iter().enumerate() {
        let manifest = if versioned {
            r#"{"name":"lib","version":"1.0.0"}"#
        } else {
            r#"{"name":"lib"}"#
        };
        fs::write(source.join("package.json"), manifest).unwrap();
        let app = home.join(format!("app-{index}"));
        let prefix = home.join(format!("global-{index}"));
        fs::create_dir(&app).unwrap();
        let mut owner = serde_json::json!({"name":"app"});
        owner[format!("{class}Dependencies")] = serde_json::json!({"lib":"^1"});
        let original = owner.to_string();
        fs::write(app.join("package.json"), &original).unwrap();
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts", "--json"])
            .args(flags)
            .arg("../lib");
        let unsaved = link.output().unwrap();
        assert!(unsaved.status.success(), "{class} {unsaved:?}");
        assert!(!app.join("node_modules").exists());
        assert!(!app.join("package-lock.json").exists());
        let unchanged = fs::read_to_string(app.join("package.json")).unwrap();
        assert_eq!(unchanged, original);
        let out = link.arg(format!("--save-{class}")).output().unwrap();
        assert!(out.status.success(), "{class} {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 0, "{class} {report}");
        assert!(!app.join("node_modules").exists());
        let global = if cfg!(windows) {
            prefix.join("node_modules/lib")
        } else {
            prefix.join("lib/node_modules/lib")
        };
        let target = source.canonicalize().unwrap();
        assert_eq!(global.canonicalize().unwrap(), target);
        let public = fs::read(app.join("package-lock.json")).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&public).unwrap();
        assert_eq!(lock["packages"]["../lib"][class], true);
        if versioned {
            assert_eq!(lock["packages"]["node_modules/lib"]["resolved"], "../lib");
        } else {
            assert!(lock["packages"].get("node_modules/lib").is_none());
        }
        if flags.contains(&"--only") {
            link.arg("--also=development");
        } else {
            link.arg(format!("--include={class}"));
        }
        let out = link.output().unwrap();
        assert!(out.status.success(), "{class} {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 1);
        assert_eq!(report["add"][0].get("version").is_some(), versioned);
        let local = app.join("node_modules/lib");
        assert_eq!(local.canonicalize().unwrap(), target);
        assert!(app.join("node_modules/.package-lock.json").is_file());
    }
}

// npm/cli 7acc3775 Link.linkInstall passes save to Arborist. An existing
// node_modules can identify the project even before package.json exists.
#[test]
fn link_creates_an_absent_owner_only_on_save_and_reverts_it_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    for save in [true, false] {
        let app = home.join(if save { "saved" } else { "unsaved" });
        let modules = app.join("node_modules");
        let hidden = modules.join(".package-lock.json");
        let owner = app.join("package.json");
        let public = app.join("package-lock.json");
        fs::create_dir_all(&modules).unwrap();
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join(format!("prefix-{save}")))
            .args(["link", "--offline", "--ignore-scripts", "../lib"]);
        if save {
            link.arg("--save");
            fs::create_dir(&hidden).unwrap();
            let out = link.output().unwrap();
            assert!(!out.status.success(), "{out:?}");
            assert!(String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCK"));
            assert!(!owner.exists());
            assert!(!public.exists());
            assert!(modules.join("lib").symlink_metadata().is_err());
            fs::remove_dir(&hidden).unwrap();
        }
        let out = link.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(owner.is_file(), save);
        assert_eq!(public.is_file(), save);
        assert!(hidden.is_file());
        if save {
            let pkg: serde_json::Value = serde_json::from_slice(&fs::read(owner).unwrap()).unwrap();
            let expected = serde_json::json!({"dependencies":{"lib":"file:../lib"}});
            assert_eq!(pkg, expected);
            let lock: serde_json::Value =
                serde_json::from_slice(&fs::read(public).unwrap()).unwrap();
            assert_eq!(lock["name"], "saved");
            assert_eq!(lock["packages"][""], pkg);
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js uses a
// separate linked hidden table. reify-output.js does not count its links.
#[test]
fn link_strategy_controls_the_hidden_header_and_logical_add_count() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    let cases = [
        ("hoisted", 1_usize),
        ("shallow", 1),
        ("nested", 1),
        ("linked", 0),
    ];
    for (strategy, count) in cases {
        let app = home.join(strategy);
        fs::create_dir(&app).unwrap();
        fs::write(
            app.join("package.json"),
            r#"{"name":"app","version":"2.0.0"}"#,
        )
        .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        if strategy == "nested" {
            command.args(["--install-strategy", strategy, "ln"]);
        } else {
            command.args(["link", "--install-strategy", strategy]);
        }
        let out = command
            .current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join(format!("prefix-{strategy}")))
            .args(["--offline", "--ignore-scripts", "--audit=false"])
            .args(["--save", "--json", "../lib"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{strategy} {out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], count);
        assert_eq!(report["add"].as_array().unwrap().len(), count);
        let read = |path: &str| -> serde_json::Value {
            serde_json::from_slice(&fs::read(app.join(path)).unwrap()).unwrap()
        };
        let public = read("package-lock.json");
        let hidden = read("node_modules/.package-lock.json");
        assert_eq!(public["name"], "app");
        assert_eq!(public["version"], "2.0.0");
        if strategy == "linked" {
            assert!(hidden.get("name").is_none());
            assert!(hidden.get("version").is_none());
        } else {
            assert_eq!(hidden["name"], "app");
            assert_eq!(hidden["version"], "2.0.0");
        }
        assert_eq!(hidden["packages"]["node_modules/lib"]["resolved"], "../lib");
        assert!(app.join("node_modules/lib").is_symlink());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js runs
// owner dependency events after the hidden lock is saved, before output.
#[test]
fn link_dependency_hooks_only_run_for_a_local_change_and_stop_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("lib");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","scripts":{"dependencies":"echo foreign>>events"}}"#,
    )
    .unwrap();
    let run = |dir: &std::path::Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--json"])
            .args(args)
            .output()
            .unwrap()
    };
    let registration = run(&source, &[]);
    assert!(registration.status.success(), "{registration:?}");
    for mode in ["normal", "ignored", "failure", "missing-shell"] {
        let app = home.join(mode);
        fs::create_dir(&app).unwrap();
        let events = app.join("events");
        let mut owner = serde_json::json!({
            "name":"app","version":"1.2.3","scripts":{
                "predependencies":"echo pre>>events",
                "dependencies":"echo main>>events",
                "postdependencies":"echo post>>events",
                "install":"echo unexpected>>events"
            }
        });
        if mode == "failure" {
            owner["scripts"]["dependencies"] = "exit 8".into();
        }
        fs::write(app.join("package.json"), owner.to_string()).unwrap();
        for option in ["--dry-run", "--package-lock-only"] {
            let preview = run(&app, &[option, "lib"]);
            assert!(preview.status.success(), "{preview:?}");
            assert!(!events.exists());
        }
        let mut args = vec!["--save", "../lib"];
        if mode == "ignored" {
            args.push("--ignore-scripts");
        } else if mode == "normal" {
            args.push("--foreground-scripts");
        } else if mode == "missing-shell" {
            args.push("--script-shell=missing-local-shell");
        }
        let out = run(&app, &args);
        // npm/cli 7acc3775 node_modules/@npmcli/run-script/lib/run-script-pkg.js
        // emits notice-level banners only for inherited stdio.
        let stderr = String::from_utf8_lossy(&out.stderr);
        if mode == "normal" {
            let event = "notice run app@1.2.3 dependencies";
            assert!(stderr.contains(event), "{stderr}");
            assert!(stderr.contains("notice run echo main>>events"), "{stderr}");
        } else {
            assert!(!stderr.contains("notice run"), "{stderr}");
        }
        if mode == "failure" {
            assert_eq!(out.status.code(), Some(8), "{out:?}");
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], 8);
            assert_eq!(report["error"]["summary"], "command failed");
            assert!(report.get("added").is_none());
        } else if mode == "missing-shell" {
            assert!(!out.status.success(), "{out:?}");
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], "ENOENT");
            let expected = "spawn missing-local-shell ENOENT";
            assert_eq!(report["error"]["summary"], expected);
        } else {
            assert!(out.status.success(), "{out:?}");
        }
        assert!(app.join("node_modules/lib").is_symlink());
        assert!(app.join("package-lock.json").is_file());
        assert!(app.join("node_modules/.package-lock.json").is_file());
        let replay = run(&app, &["--save", "../lib"]);
        assert!(replay.status.success(), "{replay:?}");
        if matches!(mode, "ignored" | "missing-shell") {
            assert!(!events.exists());
        } else {
            let log = fs::read_to_string(events).unwrap();
            let expected = if mode == "failure" {
                vec!["pre"]
            } else {
                vec!["pre", "main", "post"]
            };
            assert_eq!(log.lines().collect::<Vec<_>>(), expected);
        }
    }
    assert!(!source.join("events").exists());
}

// npm/cli 7acc3775 workspaces/arborist/lib/diff.js treats a missing
// command as CHANGE even when the symlink and its version are identical.
#[test]
fn link_repairs_missing_commands_and_rolls_back_only_the_repair() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    let source = home.join("lib");
    let prefix = home.join("global");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(project.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","bin":{"tool":"cli.js"}}"#,
    )
    .unwrap();
    fs::write(source.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    let run = |flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts", "--json", "--save"])
            .args([flag, "../lib"])
            .output()
            .unwrap()
    };
    let local = project.join("node_modules");
    let (global, command, tool) = if cfg!(windows) {
        (
            prefix.join("node_modules"),
            prefix.join("tool.cmd"),
            "tool.cmd",
        )
    } else {
        (
            prefix.join("lib/node_modules"),
            prefix.join("bin/tool"),
            "tool",
        )
    };
    let bin = local.join(".bin").join(tool);
    let out = run("--no-bin-links");
    assert!(out.status.success(), "{out:?}");
    assert!(!bin.exists() && !command.exists());
    let hidden = local.join(".package-lock.json");
    fs::remove_file(&hidden).unwrap();
    fs::create_dir(&hidden).unwrap();
    let out = run("--bin-links");
    assert!(!out.status.success(), "{out:?}");
    assert!(local.join("lib").is_symlink());
    assert!(global.join("lib").is_symlink());
    assert!(bin.symlink_metadata().is_err());
    assert!(command.symlink_metadata().is_err());
    fs::remove_dir(hidden).unwrap();
    for changed in [1, 0] {
        let out = run("--bin-links");
        assert!(out.status.success(), "{out:?}");
        assert!(bin.is_file() && command.is_file());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["added"], 0);
        assert_eq!(report["changed"], changed);
        if changed == 1 {
            let change = &report["change"][0];
            assert_eq!(change["from"]["name"], "lib");
            assert_eq!(change["to"], change["from"]);
        }
    }
    // The publisher may add a second executable in a later manifest.
    // Preserve the first command across both rollback and a clean retry.
    fs::write(
        source.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","bin":{"tool":"cli.js","new-tool":"cli.js"}}"#,
    )
    .unwrap();
    let new_bin = bin.with_file_name(if cfg!(windows) {
        "new-tool.cmd"
    } else {
        "new-tool"
    });
    let hidden = local.join(".package-lock.json");
    fs::remove_file(&hidden).unwrap();
    fs::create_dir(&hidden).unwrap();
    let out = run("--bin-links");
    assert!(!out.status.success(), "{out:?}");
    assert!(bin.is_file() && command.is_file());
    assert!(new_bin.symlink_metadata().is_err());
    fs::remove_dir(hidden).unwrap();
    let out = run("--bin-links");
    assert!(out.status.success(), "{out:?}");
    assert!(bin.is_file() && new_bin.is_file());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["changed"], 1);
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js adjusts
// peer metadata in the ideal tree. The on-disk manifest keeps its policy.
#[test]
fn link_writes_the_edited_peer_policy_only_to_the_lock() {
    use serde_json::json;
    for (flag, section, optional) in [
        ("--save", "peerDependencies", json!(true)),
        ("--save-peer", "peerDependencies", json!(false)),
        ("--save-prod", "dependencies", json!(null)),
        ("--save-optional", "optionalDependencies", json!(null)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let project = home.join("app");
        fs::create_dir(&project).unwrap();
        fs::create_dir(home.join("lib")).unwrap();
        let app = json!({
            "name":"app","peerDependencies":{"lib":"^1"},
            "peerDependenciesMeta":{"lib":{"optional":true}}
        });
        let path = project.join("package.json");
        fs::write(&path, app.to_string()).unwrap();
        fs::write(
            home.join("lib/package.json"),
            r#"{"name":"lib","version":"1.0.0"}"#,
        )
        .unwrap();
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "../lib"]);
        let prior = json!({"lockfileVersion":3,"requires":true,"packages":{"":app}});
        fs::write(project.join("package-lock.json"), prior.to_string()).unwrap();
        let out = link.arg(flag).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let pkg: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let raw = fs::read(project.join("package-lock.json")).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        let root = &lock["packages"][""];
        let meta = "peerDependenciesMeta";
        assert_eq!(pkg[section]["lib"], "file:../lib");
        assert_eq!(root[section]["lib"], "file:../lib");
        assert_eq!(pkg[meta], app[meta]);
        assert_eq!(root[meta]["lib"]["optional"], optional, "{flag}");
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js
// inferSaveType gives dev precedence over optional and peer declarations.
#[test]
fn link_uses_the_effective_dev_edge_for_omission_and_lock_flags() {
    for class in ["optional", "peer"] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let project = home.join("app");
        fs::create_dir(&project).unwrap();
        fs::create_dir(home.join("lib")).unwrap();
        let field = format!("{class}Dependencies");
        let mut owner = serde_json::json!({"name":"app","devDependencies":{"lib":"^1"}});
        owner[&field] = serde_json::json!({"lib":"^1"});
        fs::write(project.join("package.json"), owner.to_string()).unwrap();
        fs::write(
            home.join("lib/package.json"),
            r#"{"name":"lib","version":"1.0.0"}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "--save"])
            .args(["--omit", class, "../lib"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(project.join("node_modules/lib").is_symlink());
        for path in ["package-lock.json", "node_modules/.package-lock.json"] {
            let raw = fs::read(project.join(path)).unwrap();
            let lock: serde_json::Value = serde_json::from_slice(&raw).unwrap();
            let packages = &lock["packages"];
            assert_eq!(packages["../lib"]["dev"], true);
            assert!(packages["../lib"].get(class).is_none());
            if path == "package-lock.json" {
                let root = &packages[""];
                assert_eq!(root["devDependencies"]["lib"], "file:../lib");
                assert_eq!(root[&field]["lib"], "file:../lib");
                assert!(root.get("dependencies").is_none());
            }
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/add-rm-pkg-deps.js saveBundle
// adds to the list already expanded by @npmcli/package-json normalize.
#[test]
fn link_expands_existing_bundle_declarations_before_saving_the_new_edge() {
    use serde_json::json;
    for (key, bundle, add, expected) in [
        ("bundleDependencies", true, true, json!(["lib", "other"])),
        ("bundleDependencies", false, true, json!(["lib"])),
        ("bundleDependencies", true, false, json!(["other"])),
        ("bundledDependencies", true, false, json!(["other"])),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let app = home.join("app");
        let other = app.join("node_modules/other");
        fs::create_dir_all(&other).unwrap();
        fs::create_dir(home.join("lib")).unwrap();
        let mut owner = json!({"name":"app","dependencies":{"other":"1.0.0"}});
        owner[key] = bundle.into();
        let path = app.join("package.json");
        fs::write(&path, owner.to_string()).unwrap();
        for (name, dir) in [("other", other), ("lib", home.join("lib"))] {
            let pkg = json!({"name":name,"version":"1.0.0"});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "--save", "../lib"]);
        if add {
            link.arg("--save-bundle");
        }
        let out = link.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let pkg: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let raw = fs::read(app.join("package-lock.json")).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(pkg["bundleDependencies"], expected);
        assert_eq!(lock["packages"][""]["bundleDependencies"], expected);
        if key == "bundledDependencies" {
            assert_eq!(pkg[key], bundle);
            assert!(lock["packages"][""].get(key).is_none());
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/reify.js and
// package-json/lib/update-dependencies.js restore original prod/peer mirrors.
#[test]
fn link_keeps_original_prod_peer_mirrors_only_on_disk() {
    for (flag, expected) in [("--save-peer", "file:../lib"), ("--save-dev", "^1")] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let app = home.join("app");
        fs::create_dir(&app).unwrap();
        fs::create_dir(home.join("lib")).unwrap();
        let owner = serde_json::json!({
            "name":"app","dependencies":{"lib":"^1"},"peerDependencies":{"lib":"^1"}
        });
        let path = app.join("package.json");
        fs::write(&path, owner.to_string()).unwrap();
        fs::write(
            home.join("lib/package.json"),
            r#"{"name":"lib","version":"1.0.0"}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", flag, "../lib"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let pkg: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let raw = fs::read(app.join("package-lock.json")).unwrap();
        let lock: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        let root = &lock["packages"][""];
        assert_eq!(pkg["peerDependencies"]["lib"], expected);
        assert_eq!(pkg["dependencies"]["lib"], expected);
        assert_eq!(root["peerDependencies"]["lib"], expected);
        assert!(root.get("dependencies").is_none());
        if flag == "--save-dev" {
            assert_eq!(root["devDependencies"]["lib"], "file:../lib");
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/shrinkwrap.js save() logs
// an explicit conversion of the public lock and leaves the hidden lock v3.
#[test]
fn link_converts_a_consistent_v2_lock_and_preserves_unmatched_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let project = home.join("app");
    fs::create_dir(&project).unwrap();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(project.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    let path = project.join("package-lock.json");
    let run = |version: &str, level: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "--save", "../lib"])
            .args(["--lockfile-version", version, "--loglevel", level])
            .output()
            .unwrap()
    };
    let first = run("2", "warn");
    assert!(first.status.success(), "{first:?}");
    let raw = fs::read(&path).unwrap();
    let mut old: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    old["dependencies"]["lib"]["custom"] = true.into();
    let modified = old.to_string();
    fs::write(&path, &modified).unwrap();
    let out = run("3", "warn");
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EINVALIDLOCK"));
    assert_eq!(fs::read_to_string(&path).unwrap(), modified);
    for level in ["warn", "error"] {
        fs::write(&path, &raw).unwrap();
        let out = run("3", level);
        assert!(out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let warning = "Converting lock file (package-lock.json) from v2 -> v3";
        assert_eq!(err.contains(warning), level == "warn", "{err}");
        let lock: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(lock["lockfileVersion"], 3);
        assert_eq!(lock["packages"], old["packages"]);
        assert!(lock.get("dependencies").is_none());
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
// sorts placeDeps by edge.name, lib/utils/reify-output.js walks in reverse.
#[test]
fn link_reports_multiple_additions_in_reverse_english_name_order() {
    for flag in ["--json", "--long"] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let app = home.join("app");
        fs::create_dir(&app).unwrap();
        fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
        let mut link = Command::new(env!("CARGO_BIN_EXE_mod"));
        link.current_dir(&app)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "--save", flag])
            .arg("--no-color");
        for name in ["a-a", "z", "a_a", "a.b", "a1"] {
            let dir = home.join(name);
            fs::create_dir(&dir).unwrap();
            let pkg = serde_json::json!({"name":name,"version":"1.0.0"});
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            link.arg(format!("../{name}"));
        }
        let out = link.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let expected = ["z", "a1", "a.b", "a-a", "a_a"];
        if flag == "--json" {
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["added"], 5);
            for (index, name) in expected.into_iter().enumerate() {
                assert_eq!(report["add"][index]["name"], name);
            }
        } else {
            let stdout = String::from_utf8(out.stdout).unwrap();
            let mut lines = stdout.lines();
            for name in expected {
                assert_eq!(lines.next().unwrap(), format!("add {name} 1.0.0"));
            }
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/isolated-reifier.js
// getKey and lib/utils/reify-output.js. Only the action label uses the
// proxy identity; the symlink and reported package version are unchanged.
#[test]
fn linked_directory_preview_and_long_output_use_the_same_proxy_name() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let app = home.join("app");
    let lib = home.join("lib");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    let run = |dir: &std::path::Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", home.join("store"))
            .args(["link", "--offline", "--ignore-scripts", "--no-color"])
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&lib, &[]);
    assert!(out.status.success(), "{out:?}");
    for flag in ["--dry-run", "--long"] {
        let out = run(&app, &["--install-strategy=linked", flag, "../lib"]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let label = "add lib@undefined-gRILsbNwIqWa1QQBVE1CmQ 1.0.0";
        assert_eq!(stdout.lines().next(), Some(label));
        assert!(stdout.contains("up to date in "), "{stdout}");
        let dest = app.join("node_modules/lib");
        assert_eq!(dest.is_symlink(), flag == "--long");
    }
}

#[test]
fn link_checks_required_engines_in_each_ideal_tree_before_publication() {
    // npm/cli 7acc3775 Link.linkPkg, Link.linkInstall and Arborist
    // build-ideal-tree.js #checkEngineAndPlatform. A directory argument
    // builds two trees, while a registered name builds only the local one.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let lib = root.join("lib");
    let prefix = root.join("global");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    let manifest = r#"{"name":"app"}"#;
    fs::write(app.join("package.json"), manifest).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","engines":{"npm":"<1"}}"#,
    )
    .unwrap();
    let link = |dir: &std::path::Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    for out in [
        link(&lib, &["--engine-strict"]),
        link(&app, &["--engine-strict", "true", "--save", "../lib"]),
    ] {
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
    }
    assert!(!prefix.exists());
    assert!(!app.join("node_modules").exists());
    assert!(!app.join("package-lock.json").exists());
    let saved = fs::read_to_string(app.join("package.json")).unwrap();
    assert_eq!(saved, manifest);

    let out = link(&app, &["--engine-strict=false", "../lib"]);
    assert!(out.status.success(), "{out:?}");
    let warnings = String::from_utf8_lossy(&out.stderr);
    assert_eq!(warnings.matches("EBADENGINE").count(), 4, "{warnings}");
    let out = link(&app, &["--engine-strict", "--force", "lib"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
    let out = link(&app, &["--loglevel=error", "lib"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));

    fs::write(
        app.join("package.json"),
        r#"{"name":"app","engines":{"npm":"<1"}}"#,
    )
    .unwrap();
    fs::write(lib.join("package.json"), r#"{"name":"lib"}"#).unwrap();
    let out = link(&app, &["--engine-strict", "lib"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
}

#[test]
fn link_checks_required_platforms_on_the_host_even_with_an_override() {
    // npm/cli 7acc3775 workspaces/arborist/lib/arborist/build-ideal-tree.js
    // #checkEngineAndPlatform checks the host for both link and target.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let lib = root.join("lib");
    let prefix = root.join("global");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"lib","version":"1.0.0","cpu":["impossible"]}"#,
    )
    .unwrap();
    let link = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .output()
            .unwrap()
    };
    let out = link(&["--cpu", "impossible", "--save", "../lib"]);
    assert!(!out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("EBADPLATFORM"), "{err}");
    assert!(err.contains("Unsupported platform for lib@1.0.0"), "{err}");
    assert!(!prefix.exists());
    assert!(!app.join("node_modules").exists());
    assert!(!app.join("package-lock.json").exists());
    let out = link(&["--force", "../lib"]);
    assert!(out.status.success(), "{out:?}");
    assert!(app.join("node_modules/lib/package.json").is_file());
    let out = link(&["lib"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("EBADPLATFORM"));

    // The optional branch ignores force, accepts platform overrides and
    // preserves the resolution when the package cannot be placed locally.
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("package.json"), "{}").unwrap();
    let optional = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&other)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts"])
            .args(args)
            .arg("lib")
            .output()
            .unwrap()
    };
    let save = ["--save-optional", "--force"];
    for args in [&save[..], &["--engine-strict"]] {
        let out = optional(args);
        assert!(out.status.success(), "{out:?}");
        assert!(!other.join("node_modules").exists());
    }
    let lock = fs::read(other.join("package-lock.json")).unwrap();
    let lock: serde_json::Value = serde_json::from_slice(&lock).unwrap();
    assert_eq!(lock["packages"]["../lib"]["optional"], true);
    assert_eq!(lock["packages"]["node_modules/lib"]["link"], true);
    let out = optional(&["--cpu=impossible"]);
    assert!(out.status.success(), "{out:?}");
    assert!(other.join("node_modules/lib/package.json").is_file());
}

// npm/cli test/lib/commands/link.js "link global linked pkg to local workspace
// using args" with config validation before registration and owner hooks.
#[test]
fn link_workspace_config_is_checked_before_registration_and_used_by_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let project = home.join("app");
    let prefix = home.join("store");
    fs::create_dir_all(project.join("child")).unwrap();
    fs::create_dir(home.join("lib")).unwrap();
    fs::write(
        home.join("lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        project.join("child/package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
    let owner = serde_json::json!({
        "name": "app",
        "workspaces": ["child"],
        "scripts": { "dependencies": "node probe.cjs" }
    });
    fs::write(project.join("package.json"), owner.to_string()).unwrap();
    fs::write(
        project.join("probe.cjs"),
        r#"const e = process.env
require('fs').writeFileSync('agent', [e.npm_config_user_agent,
  e.npm_config_prefer_offline, e.npm_config_audit].join(':'))"#,
    )
    .unwrap();
    let config = home.join("user.conf");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "-w", "child", "../lib"])
            // npm/cli@7acc3775 link.js spreads flatOptions into both
            // reifiers. nopt consumes the operands before npa sees them.
            .args(["--prefer-online", "false", "--prefer-offline", "true"])
            .args(["--audit", "false", "--user-agent", "scope/{workspaces}"])
            .args(["--strict-npmrc", "true", "--userconfig"])
            .arg(&config)
            .output()
            .unwrap()
    };
    fs::write(&config, "unknown-cli-demo=nonpublic-value\n").unwrap();
    let rejected = run();
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(error.contains("EUNKNOWNCONFIG"), "{error}");
    assert!(!error.contains("nonpublic-value"));
    assert!(!prefix.exists());
    assert!(!project.join("node_modules").exists());
    assert!(!project.join("agent").exists());

    // The npm oracle needs an existing global prefix for the successful pass.
    fs::create_dir_all(prefix.join("lib")).unwrap();
    fs::write(&config, "").unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    let agent = fs::read_to_string(project.join("agent")).unwrap();
    assert_eq!(agent, "scope/true:true:");
}

// npm/cli test/lib/commands/link.js, "hash character in working directory
// path", extended to the directory spec normalized by Link.linkInstall.
#[test]
fn link_resolves_relative_file_urls_from_the_invocation_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app#1");
    let lib = root.join("lib space");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"space","version":"1.0.0"}"#,
    )
    .unwrap();
    for spec in [
        "../absent/../lib space",
        "file://../lib space",
        "file:///../lib space",
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("npm_config_cache", root.join("cache"))
            .args(["link", "--prefix"])
            .arg(root.join("global"))
            .args(["--offline", "--ignore-scripts", spec])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(!root.join("absent").exists());
        let dest = app.join("node_modules/space");
        assert_eq!(dest.canonicalize().unwrap(), lib.canonicalize().unwrap());
    }
}

// npm/cli 7acc3775 test/lib/commands/link.js "link to globalDir when in
// current working dir of pkg and no args", after Link.exec filters self.
#[test]
fn link_filters_lexical_self_arguments_before_planning_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    fs::write(
        app.join("package.json"),
        r#"{"name":"owner","version":"1.0.0"}"#,
    )
    .unwrap();
    let prefix = root.join("store");
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&app)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", &prefix)
        .env("npm_config_cache", root.join("cache"))
        .args(["link", "--verbose", "--json", "--offline", "--ignore-scripts"])
        .args(["", "./absent/.."])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["added"], 1);
    assert_eq!(report["add"][0]["name"], "owner");
    let base = if cfg!(windows) {
        prefix
    } else {
        prefix.join("lib")
    };
    let link = base.join("node_modules/owner");
    assert_eq!(link.canonicalize().unwrap(), app.canonicalize().unwrap());
    assert!(!app.join("node_modules").exists());
    assert!(!app.join("absent").exists());
}

// npm/cli 7acc3775 test/lib/commands/link.js "link global linked pkg to
// local nm when using args", with PackageJson.normalize's binDir step.
#[test]
fn link_expands_directory_commands_without_editing_the_source_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app = root.join("app");
    let lib = root.join("lib");
    let prefix = root.join("global");
    fs::create_dir(&app).unwrap();
    fs::create_dir_all(lib.join("tools")).unwrap();
    fs::write(app.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let source = r#"{"name":"lib","version":"1.0.0","directories":{"bin":"tools"}}"#;
    fs::write(lib.join("tools/tool"), "#!/usr/bin/env node\n").unwrap();
    let link = |flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&app)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &prefix)
            .args(["link", "--offline", "--ignore-scripts", "--save"])
            .args([flag, "../lib"])
            .output()
            .unwrap()
    };
    // npm/cli@7acc3775 link.js normalizes a directory before saving.
    // normalize.js syncSteps interpolates pkgId before inspecting bin.
    let file = lib.join("package.json");
    for version in [r#"{"toString":0}"#, r#"[{"toString":null}]"#] {
        let invalid = format!(r#"{{"name":"lib","version":{version},"bin":[1]}}"#);
        fs::write(&file, &invalid).unwrap();
        let out = link("--no-bin-links");
        assert!(!out.status.success(), "{out:?}");
        let log = String::from_utf8_lossy(&out.stderr);
        let message = "Cannot convert object to primitive value";
        assert!(log.contains(message), "{log}");
        assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
        assert!(!app.join("node_modules/lib").exists());
        assert!(!app.join("package-lock.json").exists());
        assert!(!prefix.join("node_modules/lib").exists());
        assert!(!prefix.join("lib/node_modules/lib").exists());
    }
    fs::write(&file, source).unwrap();
    let (local, global) = if cfg!(windows) {
        ("node_modules/.bin/tool.cmd", "tool.cmd")
    } else {
        ("node_modules/.bin/tool", "bin/tool")
    };
    for (flag, enabled) in [("--no-bin-links", false), ("--bin-links", true)] {
        let out = link(flag);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(app.join(local).is_file(), enabled);
        assert_eq!(prefix.join(global).is_file(), enabled);
        for lock in ["package-lock.json", "node_modules/.package-lock.json"] {
            let data = fs::read(app.join(lock)).unwrap();
            let doc: serde_json::Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(doc["packages"]["../lib"]["bin"]["tool"], "tools/tool");
        }
        assert_eq!(fs::read_to_string(lib.join("package.json")).unwrap(), source);
    }
}
