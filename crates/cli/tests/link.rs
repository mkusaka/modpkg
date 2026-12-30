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
        if let Some(section) = section {
            let pkg: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(pkg[section]["lib"], "file:../lib", "{args:?} {pkg}");
            if args.contains(&"--save-bundle") {
                assert_eq!(pkg["bundleDependencies"], serde_json::json!(["lib"]));
            }
        } else {
            assert_eq!(raw, manifest, "{rc} {args:?}");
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
    let out = link(&["--no-package-lock", "--save", "lib"]);
    assert!(out.status.success(), "{out:?}");
    assert!(root.join("node_modules/lib/package.json").is_file());
    assert!(!root.join("package-lock.json").exists());
}
