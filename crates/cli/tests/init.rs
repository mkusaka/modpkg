use std::{fs, process::Command};

// The default tempfile prefix starts with a dot, which is invalid when
// npm init -y derives the package name from the directory itself.
fn unnamed_project() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("app-").tempdir().unwrap()
}

#[test]
fn init_prefix_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Example");
    let child = root.join("lib");
    fs::create_dir_all(&child).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap()
    };
    assert!(run(&["init", "-y"]).status.success());
    let bytes = fs::read(root.join("package.json")).unwrap();
    let pkg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pkg["name"], "example");
    assert_eq!(pkg["type"], "commonjs");
    assert!(run(&["init", "-y"]).status.success());
    assert_eq!(fs::read(root.join("package.json")).unwrap(), bytes);
    for (cmd, path) in [
        ("prefix", root.clone()),
        ("root", root.join("node_modules")),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg(cmd)
            .current_dir(&child)
            .output()
            .unwrap();
        assert!(out.status.success());
        let printed = String::from_utf8(out.stdout).unwrap();
        assert!(
            std::path::Path::new(printed.trim()).ends_with(path.strip_prefix(tmp.path()).unwrap())
        );
    }
}

fn init(root: &std::path::Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env_remove("npm_config_init_private")
        .env_remove("NPM_CONFIG_INIT_PRIVATE")
        .env_remove("npm_config_prefer_offline")
        .env_remove("NPM_CONFIG_PREFER_OFFLINE")
        .env_remove("npm_config_prefer_online")
        .env_remove("NPM_CONFIG_PREFER_ONLINE")
        .arg("init")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}
fn read(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap()).unwrap()
}

// npm/cli 7acc3775 workspaces/config/test/index.js "exclusive options
// conflict" before test/lib/commands/init.js workspace creation.
#[test]
fn init_validates_save_types_before_creating_workspaces() {
    let tmp = unnamed_project();
    let root = tmp.path();
    for flags in [
        &["-D", "--save-peer=false"][..],
        &["--no-save-dev", "--save-peer"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["init", "-y", "-w", "packages/app"])
            .args(flags)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{flags:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        let conflict = "--save-peer cannot be provided when using --save-dev";
        assert!(err.contains(conflict), "{err}");
        assert!(!root.join("package.json").exists());
        assert!(!root.join("packages").exists());
        assert!(!root.join("package-lock.json").exists());
    }
    init(root, &["-y", "-O", "false", "-E", "-B"], true);
    let pkg = read(root);
    assert!(pkg.get("optionalDependencies").is_none());
    assert!(pkg.get("bundleDependencies").is_none());
}

// npm/cli 7acc3775 test/lib/commands/init.js "classic npm init -y",
// node_modules/nopt/lib/nopt-lib.js scalar String lookahead.
#[test]
fn bare_template_strings_leave_following_switches_intact() {
    for (name, email, license) in [
        (
            "--init-author-name",
            "--init-author-email",
            "--init-license",
        ),
        (
            "--init.author.name",
            "--init.author.email",
            "--init.license",
        ),
    ] {
        let tmp = unnamed_project();
        let root = tmp.path();
        init(root, &[name, "-y", "--init-private", license], true);
        let pkg = read(root);
        assert_eq!(pkg["private"], true);
        assert!(pkg.get("license").is_none());
        assert!(pkg.get("author").is_none());

        fs::remove_file(root.join("package.json")).unwrap();
        let args = [name, "Alice", email, "--init-license=MIT", "-y"];
        init(root, &args, true);
        let pkg = read(root);
        assert_eq!(pkg["author"], "Alice");
        assert_eq!(pkg["license"], "MIT");
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "workspaces" / "no args -- yes".
// The template and setWorkspace write before update-workspaces.js passes
// flatOptions.dryRun to Arborist.
#[test]
fn workspace_init_dry_run_only_suppresses_dependency_writes() {
    for (setting, flag, installed) in [
        ("false", "--dry-run", false),
        ("true", "--no-dry-run", true),
        ("true", "--dry-run=false", true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::write(root.join(".npmrc"), format!("dry-run={setting}\n")).unwrap();
        let args = ["-y", "-w", "member", "--offline", "--ignore-scripts", flag];
        init(root, &args, true);
        assert_eq!(read(root)["workspaces"], serde_json::json!(["member"]));
        assert_eq!(read(&root.join("member"))["name"], "member");
        assert_eq!(root.join("node_modules/member").exists(), installed);
        assert_eq!(root.join("package-lock.json").exists(), installed);
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js passes flatOptions to
// Arborist. Extend test/lib/commands/init.js "workspaces" / "no args -- yes"
// with a packed file dependency whose required peer is absent offline.
#[test]
fn workspace_init_applies_peer_options_to_the_dependency_tree() {
    for (flag, legacy) in [
        ("--legacy-peer-deps", true),
        ("--no-legacy-peer-deps", false),
        ("--legacy-peer-deps=false", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","dependencies":{"vendor":"file:vendor"}}"#,
        )
        .unwrap();
        fs::write(
            root.join(".npmrc"),
            format!("legacy-peer-deps={}\ncache=./empty-cache\n", !legacy),
        )
        .unwrap();
        let vendor = root.join("vendor");
        fs::create_dir(&vendor).unwrap();
        let pkg = serde_json::json!({
            "name": "vendor",
            "version": "1.0.0",
            "peerDependencies": {"missing-init-peer": "1.0.0"}
        });
        fs::write(vendor.join("package.json"), pkg.to_string()).unwrap();
        let args = [
            "-y",
            "-w",
            "member",
            "--offline",
            "--ignore-scripts",
            "--install-links",
            "--strict-peer-deps",
            "--prefer-dedupe",
            flag,
        ];
        init(root, &args, legacy);
        assert_eq!(read(&root.join("member"))["name"], "member");
        assert_eq!(root.join("package-lock.json").exists(), legacy);
        assert_eq!(root.join("node_modules/vendor").exists(), legacy);
        assert!(!root.join("node_modules/missing-init-peer").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "workspaces" / "no args -- yes".
// lib/utils/update-workspaces.js passes the member names as updates, so
// Arborist saves the ideal lock even when save is explicitly false.
#[test]
fn workspace_init_keeps_lock_updates_separate_from_save() {
    for (args, lock, installed) in [
        (&["--no-save"][..], true, true),
        (&["--save", "false", "--package-lock-only"], true, false),
        (&["-S", "--no-package-lock"], false, true),
        (&["--no-save", "--no-workspaces-update"], false, false),
        (&[][..], true, true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join(".npmrc"), "save=false\n").unwrap();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        let mut flags = vec!["-y", "-w", "member", "--offline", "--ignore-scripts"];
        flags.extend_from_slice(args);
        init(root, &flags, true);
        let pkg = read(root);
        assert_eq!(pkg["workspaces"], serde_json::json!(["member"]));
        assert!(pkg.get("dependencies").is_none());
        assert_eq!(root.join("node_modules/member").exists(), installed);
        let path = root.join("package-lock.json");
        assert_eq!(path.is_file(), lock, "{args:?}");
        if lock {
            let bytes = fs::read(path).unwrap();
            let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(data["packages"]["node_modules/member"]["link"], true);
        }
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js spreads flatOptions
// into reify, including the public lock formatting choice.
#[test]
fn workspace_init_applies_lock_format_before_install() {
    for flags in [
        &["--no-format-package-lock"][..],
        &["--format-package-lock", "false"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        let mut args = vec!["-y", "-w", "member", "--offline", "--package-lock-only"];
        args.extend_from_slice(flags);
        init(root, &args, true);
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        assert!(!lock.contains(&b'\n'), "{flags:?}");
        let data: serde_json::Value = serde_json::from_slice(&lock).unwrap();
        assert_eq!(data["packages"]["node_modules/member"]["link"], true);
        assert!(!root.join("node_modules/member").exists());
    }
}

// npm/cli 7acc3775 workspaces/config/lib/index.js #checkDeprecated and
// lib/utils/update-workspaces.js share one config load with the template.
#[test]
fn init_reports_legacy_settings_once_per_source_before_workspace_update() {
    for workspace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::write(root.join(".npmrc"), "production=false\n").unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command.current_dir(root).args([
            "init",
            "-y",
            "--offline",
            "--ignore-scripts",
            "--loglevel=warn",
            "--global-style",
            "--init.license=MIT",
            "--legacy-bundling",
            "--no-global-style",
        ]);
        if workspace {
            command.args(["-w", "member"]);
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        let mut warnings = err.as_str();
        for key in [
            "global-style",
            "init.license",
            "legacy-bundling",
            "production",
        ] {
            let label = format!("mod warn config {key} ");
            assert_eq!(err.matches(label.as_str()).count(), 1, "{err}");
            warnings = warnings.split_once(label.as_str()).unwrap().1;
        }
        assert_eq!(root.join("package-lock.json").is_file(), workspace);
    }
}

// npm/cli/test/lib/commands/init.js and init-package-json default-input cases.
// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js
// getConfig checks non-default dotted values before dashed values.
#[test]
fn dotted_init_defaults_win_and_warn_once_per_key() {
    for silent in [false, true] {
        let tmp = unnamed_project();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(tmp.path())
            .env("npm_config_loglevel", "warn")
            .args([
                "--init.author.name",
                "First",
                "init",
                "-y",
                "--init.author.name=Final",
                "--init-author-name=Ignored",
                "--init.author.email=dev@example.invalid",
                "--init.author.url=https://example.invalid/profile",
                "--init.license=MIT",
                "--init-license=ISC",
                "--init.version",
                "2.0.0",
            ]);
        if silent {
            command.arg("--silent");
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let pkg = read(tmp.path());
        assert_eq!(pkg["version"], "2.0.0");
        assert_eq!(pkg["license"], "MIT");
        assert_eq!(
            pkg["author"],
            "Final <dev@example.invalid> (https://example.invalid/profile)"
        );
        let err = String::from_utf8(out.stderr).unwrap();
        for key in [
            "init.author.name",
            "init.author.email",
            "init.author.url",
            "init.license",
            "init.version",
        ] {
            let message = format!("mod warn config {key} ");
            assert_eq!(err.matches(message.as_str()).count(), usize::from(!silent));
        }
        assert!(!err.contains("dev@example.invalid"));
    }
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js:
// init-version uses Semver, init-author-url accepts an empty string or URL.
#[test]
fn init_validates_the_last_template_value_before_writing_the_manifest() {
    for dotted in [false, true] {
        for corrected in [false, true] {
            let tmp = unnamed_project();
            let root = tmp.path();
            let (version, url) = if dotted {
                ("--init.version", "--init.author.url")
            } else {
                ("--init-version", "--init-author-url")
            };
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(root)
                .env("npm_config_loglevel", "warn")
                .args(["init", "-y", "--init-author-name=Example"])
                .args([version, "bad-version", url, "bad-url"]);
            if corrected {
                cmd.args([version, "2.1.0", url, "https://example.invalid/home"]);
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let err = String::from_utf8(out.stderr).unwrap();
            assert!(!err.contains("bad-version") && !err.contains("bad-url"));
            let pkg = read(root);
            if corrected {
                assert!(!err.contains("invalid config"), "{err}");
                assert_eq!(pkg["version"], "2.1.0");
                assert_eq!(pkg["author"], "Example (https://example.invalid/home)");
            } else {
                assert!(err.contains("full valid SemVer string"), "{err}");
                assert!(err.contains("full url"), "{err}");
                assert_eq!(pkg["version"], "1.0.0");
                assert_eq!(pkg["author"], "Example");
            }
        }
    }
}

#[test]
fn scoped_defaults_and_detected_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("node-Test  Project.js");
    for dir in ["bin", "tests", "docs", "node_modules/mocha"] {
        fs::create_dir_all(root.join(dir)).unwrap()
    }
    for file in ["main.js", "a.js", "bin/cli.js"] {
        fs::write(root.join(file), "").unwrap()
    }
    fs::write(root.join(".npmrc"),"init-author-name=Test Author\ninit-author-email=dev@example.invalid\ninit-license=MIT\ninit-version=1.1.1\n").unwrap();
    let output = init(
        &root,
        &[
            "-y",
            "--silent",
            "--scope=demo",
            "--init-type",
            "module",
            "--init-private",
            "--init-version=2.0.0",
        ],
        true,
    );
    assert!(output.starts_with("Wrote to "));
    assert!(output.ends_with("}\n\n\n"));
    let data = read(&root);
    assert_eq!(data["name"], "@demo/test-project");
    assert_eq!(data["license"], "MIT");
    assert_eq!(data["author"], "Test Author <dev@example.invalid>");
    assert_eq!(data["version"], "2.0.0");
    assert_eq!(data["private"], true);
    assert_eq!(data["type"], "module");
    assert_eq!(data["main"], "main.js");
    assert_eq!(data["directories"]["test"], "tests");
    assert_eq!(data["directories"]["doc"], "docs");
    assert_eq!(data["scripts"]["test"], "mocha");
    assert_eq!(data["bin"]["test-project"], "bin/cli.js");
}

#[test]
fn existing_fields_and_invalid_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    fs::write(
        &manifest,
        "{\r\n\t\"name\": \"demo\",\r\n\t\"private\": false,\r\n\t\"custom\": 123\r\n}\r\n",
    )
    .unwrap();
    init(root, &["--yes", "--init-private"], true);
    assert_eq!(read(root)["custom"], 123);
    assert_eq!(read(root)["private"], false);
    assert!(
        fs::read_to_string(&manifest)
            .unwrap()
            .contains("\r\n\t\"main\"")
    );
    fs::write(&manifest, "invalid").unwrap();
    init(root, &["--yes"], false);
    assert_eq!(fs::read_to_string(manifest).unwrap(), "invalid");
}

#[test]
fn init_infers_metadata_without_copying_readme_or_disk_format_into_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("demo");
    fs::create_dir(&root).unwrap();
    let file = root.join("package.json");
    fs::write(&file, "{\r\n\t\"name\": \"demo\"\r\n}\r\n").unwrap();
    fs::write(
        root.join("README.md"),
        "# Demo\n\nFirst\nparagraph.\n\nMore.",
    )
    .unwrap();
    fs::write(root.join("index.d.ts"), "export {}").unwrap();
    let output = init(&root, &["-y", "--offline"], true);
    let data = read(&root);
    assert_eq!(data["description"], "First paragraph.");
    assert_eq!(data["types"], "./index.d.ts");
    assert!(data.get("readme").is_none());
    assert!(data.get("readmeFilename").is_none());
    let disk = fs::read_to_string(&file).unwrap();
    assert!(disk.contains("\r\n\t\"description\": \"First paragraph.\""));
    let preview = serde_json::to_string_pretty(&data).unwrap();
    assert!(output.ends_with(&format!("package.json:\n\n{preview}\n\n\n")));
    fs::write(
        &file,
        r#"{"name":"demo","readme":"Existing","readmeFilename":"old","typings":"custom.d.ts"}"#,
    )
    .unwrap();
    init(&root, &["-y", "--offline"], true);
    let data = read(&root);
    assert_eq!(data["description"], "Existing");
    assert_eq!(data["typings"], "custom.d.ts");
    for field in ["readme", "readmeFilename", "types"] {
        assert!(data.get(field).is_none(), "{field}");
    }
}

// npm/cli 7acc3775 lib/npm.js and lib/commands/init.js execWorkspaces
// select workspace filters from the highest-priority configuration layer.
#[test]
fn workspace_init_uses_configured_filters_without_merging_lower_layers() {
    for (env, cli, expected) in [
        (None, None, &["pkg/one", "pkg/two"][..]),
        (Some("pkg/env"), None, &["pkg/env"]),
        (Some("pkg/env"), Some("pkg/cli"), &["pkg/cli"]),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        let config = "workspace[]=pkg/one\nworkspace[]=pkg/two\n";
        fs::write(root.join(".npmrc"), config).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_workspace")
            .env_remove("NPM_CONFIG_WORKSPACE")
            .args(["init", "-y", "--offline", "--no-workspaces-update"]);
        if let Some(filter) = env {
            cmd.env("npm_config_workspace", filter);
        }
        if let Some(filter) = cli {
            cmd.args(["-w", filter]);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(read(root)["workspaces"], serde_json::json!(expected));
        for path in ["pkg/one", "pkg/two", "pkg/env", "pkg/cli"] {
            let manifest = root.join(path).join("package.json");
            assert_eq!(manifest.exists(), expected.contains(&path), "{path}");
        }
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn disabled_or_outside_workspace_filters_do_not_write_any_members() {
    for (filter, flag) in [
        ("pkg/two", "--no-workspaces"),
        ("../other", "--no-workspaces-update"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        fs::create_dir(&root).unwrap();
        let original = r#"{"name":"root"}"#;
        fs::write(root.join("package.json"), original).unwrap();
        let config = format!("workspace[]=pkg/one\nworkspace[]={filter}\n");
        fs::write(root.join(".npmrc"), config).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .env("HOME", &root)
            .env("USERPROFILE", &root)
            .env_remove("npm_config_workspace")
            .env_remove("NPM_CONFIG_WORKSPACE")
            .args(["init", "-y", "--offline", flag])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(!root.join("pkg").exists());
        assert!(!tmp.path().join("other").exists());
        assert_eq!(
            fs::read_to_string(root.join("package.json")).unwrap(),
            original
        );
    }
}

// npm/cli 7acc3775 lib/npm.js rejects global workspace execution
// before dispatching either the root or workspace initializer.
#[test]
fn init_global_scope_rejects_workspaces_before_writing_files() {
    for (args, allowed) in [
        (&["init", "-g"][..], false),
        (&["--location", "global", "init"], false),
        (&["init", "--location=global", "--no-global"], false),
        (&["-g", "init", "--no-global"], true),
        (&["--local", "init"], true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        let original = r#"{"name":"root"}"#;
        fs::write(&file, original).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(args)
            .args(["-y", "-w", "member", "--include-workspace-root"])
            .args(["--offline", "--no-workspaces-update"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), allowed, "{out:?}");
        assert_eq!(root.join("member/package.json").is_file(), allowed);
        if !allowed {
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains("Workspaces not supported for global packages"));
            assert_eq!(fs::read_to_string(file).unwrap(), original);
        }
    }
}

#[test]
fn init_workspaces_and_glob_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(root, &["-y", "-w", "pkg/one"], false);
    assert!(!root.join("pkg").exists());
    init(
        root,
        &[
            "-y",
            "-w",
            "pkg/one",
            "-w",
            "pkg/two",
            "--include-workspace-root",
        ],
        true,
    );
    assert_eq!(
        read(root)["workspaces"],
        serde_json::json!(["pkg/one", "pkg/two"])
    );
    assert_eq!(read(&root.join("pkg/two"))["name"], "two");
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","workspaces":["pkg/*"]}"#,
    )
    .unwrap();
    init(root, &["-y", "--workspace=pkg/three"], true);
    assert_eq!(read(root)["workspaces"], serde_json::json!(["pkg/*"]));
    assert_eq!(read(&root.join("pkg/three"))["name"], "three");
    init(root, &["-y", "-w", "../outside"], false);
}

// npm/cli 7acc3775 test/lib/commands/init.js "no args, existing folder".
// wPath resolves against the local prefix before mkdir and setWorkspace.
#[test]
fn workspace_init_resolves_in_project_paths_before_creating_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("packages/a")).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
    fs::write(
        root.join("packages/a/package.json"),
        r#"{"name":"a","version":"2.0.0"}"#,
    )
    .unwrap();
    let run = |path: &str, ok| {
        init(&root, &["-y", "--no-workspaces-update", "-w", path], ok);
    };
    run("packages/unused/../a", true);
    assert!(!root.join("packages/unused").exists());
    assert_eq!(read(&root.join("packages/a"))["version"], "2.0.0");
    assert_eq!(read(&root)["workspaces"], serde_json::json!(["packages/a"]));
    let manifest = fs::read(root.join("package.json")).unwrap();
    for path in [
        "a/..",
        "a/../../outside",
        ".git/../bad",
        "node_modules/../bad",
    ] {
        run(path, false);
    }
    assert_eq!(fs::read(root.join("package.json")).unwrap(), manifest);
    assert!(!tmp.path().join("outside").exists());
    assert!(!root.join("bad").exists());
    assert!(!root.join("node_modules").exists());
}

#[cfg(unix)]
#[test]
fn absolute_workspace_init_accepts_only_in_project_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
    let run = |path: &std::path::Path, ok| {
        let target = path.to_str().unwrap();
        init(&root, &["-y", "--no-workspaces-update", "-w", target], ok);
    };
    run(&root.join("packages/b"), true);
    assert_eq!(read(&root)["workspaces"], serde_json::json!(["packages/b"]));
    let outside = base.join("project-other");
    run(&outside, false);
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    run(&root.join("link/../bad"), false);
    assert!(!outside.exists());
    assert!(!root.join("bad").exists());
}

// npm/cli 7acc3775 init.js setWorkspace uses @npmcli/map-workspaces
// getPatterns. Invalid declarations must not be replaced with an array.
#[test]
fn workspace_configuration_errors_preserve_the_owner() {
    for (declaration, diagnostic) in [
        ("null", "Cannot read properties of null"),
        ("false", "EWORKSPACESCONFIG"),
        ("{}", "EWORKSPACESCONFIG"),
        (r#"{"packages":[]}"#, "is not iterable"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        let original = format!(r#"{{"name":"root","workspaces":{declaration}}}"#);
        fs::write(&file, &original).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["init", "-y", "-w", "member", "--no-workspaces-update"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(diagnostic), "{stderr}");
        assert_eq!(read(&root.join("member"))["name"], "member");
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 init.js: no args, existing folder, with object patterns.
#[test]
fn init_existing_member_preserves_object_workspace_patterns() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/a");
    fs::create_dir_all(&member).unwrap();
    let manifest = r#"{"name":"top-level","workspaces":{"packages":["packages/*"]}}"#;
    let path = root.join("package.json");
    fs::write(&path, manifest).unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"a","version":"2.0.0"}"#,
    )
    .unwrap();
    init(
        root,
        &["-y", "-w", "packages/a", "--no-workspaces-update"],
        true,
    );
    let pkg = read(&member);
    assert_eq!(pkg["name"], "a");
    assert_eq!(pkg["version"], "2.0.0");
    assert_eq!(pkg["type"], "commonjs");
    assert_eq!(fs::read_to_string(path).unwrap(), manifest);
}

#[test]
fn interactive_abort_and_confirmation() {
    use std::{io::Write, process::Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let run = |answer: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .arg("init")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(
            child.stdin.take().unwrap(),
            "example\n1.2.3\nSample\n\n\n\nfoo,bar\n\nMIT\nmodule\n{answer}\n"
        )
        .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        // npm/cli 7acc3775 node_modules/init-package-json/lib/init-package-json.js
        // calls read directly for confirmation, after the promzard prompts.
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("entry point: (index.js) "), "{text}");
        let ending = if answer == "no" { "Aborted.\n" } else { "" };
        let prompt = format!("Is this OK? (yes) {ending}");
        assert!(text.ends_with(&prompt), "{text}");
    };
    run("no");
    assert!(!root.join("package.json").exists());
    run("yes");
    assert_eq!(read(root)["name"], "example");
    assert_eq!(read(root)["keywords"], serde_json::json!(["foo", "bar"]));
    assert_eq!(read(root)["type"], "module");
    let saved = fs::read_to_string(root.join("package.json")).unwrap();
    assert!(saved.find("\"keywords\"").unwrap() < saved.find("\"main\"").unwrap());
}

// npm/cli 7acc3775 test/lib/commands/init.js "classic interactive npm init".
// A nullable yes operand restores prompting instead of selecting create-null.
#[test]
fn init_null_yes_restores_the_interactive_template() {
    for flags in [&["--no-yes", "null"][..], &["--yes=null"]] {
        let tmp = tempfile::tempdir().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("npm_config_yes", "true")
            .args(["init", "--offline"])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("package name:"));
        assert!(!tmp.path().join("package.json").exists());
    }
}

#[test]
#[cfg(unix)]
fn local_initializer_only() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    fs::create_dir_all(modules.join("@demo/create-app")).unwrap();
    fs::create_dir(modules.join(".bin")).unwrap();
    fs::write(
        modules.join("@demo/create-app/package.json"),
        r#"{"name":"@demo/create-app","version":"1.2.3","bin":{"create-app":"cli.js"}}"#,
    )
    .unwrap();
    let bin = modules.join(".bin/create-app");
    fs::write(
        &bin,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > arguments\nprintf '%s' \"$npm_config_node_gyp\" > configured-gyp\n",
    )
    .unwrap();
    fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
    init(
        root,
        &["@demo/app@1", "--", "--option", "space here", "--json"],
        true,
    );
    assert_eq!(
        fs::read_to_string(root.join("arguments")).unwrap(),
        "--option\nspace here\n--json\n"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_loglevel", "notice")
        .args(["create", "@demo/app@1", "--", "--token", "opaque-marker"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let notices = String::from_utf8(output.stderr).unwrap();
    assert!(notices.contains("mod notice run ***"), "{notices}");
    assert!(!notices.contains("opaque-marker"));
    assert_eq!(
        fs::read_to_string(root.join("arguments")).unwrap(),
        "--token\nopaque-marker\n"
    );
    // npm/cli 7acc3775 test/lib/commands/run.js "node-gyp config" through
    // lib/commands/init.js execCreate and config/lib/set-envs.js.
    let binary = root.join("custom node-gyp.js");
    init(
        root,
        &["@demo/app@1", "--node-gyp", binary.to_str().unwrap()],
        true,
    );
    let configured = fs::read_to_string(root.join("configured-gyp")).unwrap();
    assert_eq!(std::path::Path::new(&configured), binary);
    // npm/cli 7acc3775 test/lib/commands/init.js "npm init @scope/name@spec".
    // execCreate passes the default shell when nopt resets script-shell to null.
    fs::write(root.join(".npmrc"), "script-shell=missing-init-shell\n").unwrap();
    init(
        root,
        &["@demo/app@1", "--script-shell=null", "--", "after-reset"],
        true,
    );
    assert_eq!(
        fs::read_to_string(root.join("arguments")).unwrap(),
        "after-reset\n"
    );
    // npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js treats false as
    // null for [null, String]. It is distinct from a missing operand.
    for flags in [
        &["--no-script-shell"][..],
        &["--script-shell=false"],
        &["--script-shell", "false"],
    ] {
        let mut args = vec!["@demo/app@1"];
        args.extend_from_slice(flags);
        init(root, &args, true);
        let actual = fs::read_to_string(root.join("arguments")).unwrap();
        assert_eq!(actual, "\n");
    }
    init(root, &["@demo/app@2"], false);
    assert!(!root.join("package.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/init.js "npm init exec error" and
// lib/utils/error-message.js propagate the child status from an initializer.
#[cfg(unix)]
#[test]
fn failed_initializer_keeps_status_and_stops_workspace_updates() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"name":"project"}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    let package = root.join("node_modules/create-failing");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"create-failing","version":"1.0.0","bin":{"create-failing":"cli.js"}}"#,
    )
    .unwrap();
    let bin = root.join("node_modules/.bin/create-failing");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(&bin, "#!/bin/sh\nexit 23\n").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |flags: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["init", "--offline", "failing"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(23), "{out:?}");
        out
    };
    // npm/cli init.js execCreate also passes scriptShell to libnpmexec.
    // A failed spawn must not be reported as the initializer's own exit.
    let shell = root.join("absent-shell");
    for selector in [&[][..], &["-w", "new-member"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["init", "--json", "--silent", "--offline", "failing"])
            .args(selector)
            .arg("--script-shell")
            .arg(&shell)
            .args(["--", "--token", "private-marker"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(254), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOENT");
        assert_eq!(
            report["error"]["summary"],
            format!("spawn {} ENOENT", shell.display())
        );
        assert!(!report.to_string().contains("private-marker"));
    }
    assert!(!root.join("new-member/package.json").exists());
    let out = run(&["--loglevel=error"]);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("mod error code 23"), "{err}");
    assert!(err.contains("mod error command failed"), "{err}");
    assert!(err.contains("create-failing"), "{err}");
    let out = run(&[
        "--json",
        "--silent",
        "-w",
        "first",
        "-w",
        "second",
        "--",
        "--token",
        "private-marker",
    ]);
    assert!(out.stderr.is_empty(), "{out:?}");
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["error"]["code"], 23);
    assert_eq!(data["error"]["summary"], "command failed");
    assert!(!data.to_string().contains("private-marker"));
    assert!(root.join("first").is_dir());
    assert!(!root.join("second").exists());
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest
    );
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js "color".
// lib/npm.js exports COLOR to the initializer separately from child switches.
#[cfg(unix)]
#[test]
fn init_sets_color_for_local_initializers_without_consuming_child_options() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let package = root.join("node_modules/create-demo");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"create-demo","version":"1.0.0","bin":{"create-demo":"cli.js"}}"#,
    )
    .unwrap();
    let bin = root.join("node_modules/.bin/create-demo");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(
        &bin,
        "#!/bin/sh\nprintf '%s %s' \"$COLOR\" \"$1\" > result\n",
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    for (options, expected) in [
        (&["--color", "always", "init"][..], "1"),
        (&["init", "--color=always"], "1"),
        (&["init", "--no-color"], "0"),
        (&["create", "--color", "false"], "0"),
        (&["init", "--color=always", "--color=true"], "0"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(options)
            .args(["--offline", "demo", "--", "--color=always"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{options:?} {out:?}");
        let result = fs::read_to_string(root.join("result")).unwrap();
        assert_eq!(result, format!("{expected} --color=always"));
        fs::remove_file(root.join("result")).unwrap();
    }
    // npm/cli 7acc3775 lib/commands/init.js execCreate passes the
    // flattened config, while post-separator switches belong to the child.
    fs::write(
        &bin,
        r#"#!/bin/sh
printf '%s\n' "$npm_config_long" "$npm_config_parseable" "$npm_config_depth" "$@" > display
"#,
    )
    .unwrap();
    for args in [
        &["demo", "-l", "-p", "--no-progress", "--depth=2"][..],
        &[
            "--long",
            "true",
            "--parseable",
            "demo",
            "--unicode",
            "--depth",
            "2",
        ],
    ] {
        let mut flags = vec!["--offline", "--no-update-notifier"];
        flags.extend_from_slice(args);
        flags.extend(["--", "--no-parseable", "--no-long", "--depth=4"]);
        init(root, &flags, true);
        let text = fs::read_to_string(root.join("display")).unwrap();
        let expected = "true\ntrue\n2\n--no-parseable\n--no-long\n--depth=4\n";
        assert_eq!(text, expected);
    }
    // npm/cli 7acc3775 init.js execCreate and update-workspaces.js use
    // npm's tag, save-prefix and user-agent rather than initializer argv.
    fs::write(
        &bin,
        r#"#!/bin/sh
printf '%s\n' "$npm_config_tag" "$npm_config_save_prefix" "$npm_config_user_agent" "$@" > options
"#,
    )
    .unwrap();
    for args in [
        &["--tag", "beta", "init", "demo", "--save-prefix=~"][..],
        &["init", "--tag=beta", "--save-prefix", "~", "demo"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--offline", "--user-agent", "demo-{workspaces}"])
            .args(["--", "--tag", "child"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let values = fs::read_to_string(root.join("options")).unwrap();
        assert_eq!(values, "beta\n~\ndemo-false\n--tag\nchild\n");
    }
    // An explicit false is still an initializer option. The child receives
    // an empty env value only when it resets a non-default inherited value.
    fs::write(
        &bin,
        r#"#!/bin/sh
printf '%s' "${npm_config_init_private-unset}" > private
"#,
    )
    .unwrap();
    for (inherited, flag, expected) in [
        (false, "--init-private", "true"),
        (false, "--no-init-private", "unset"),
        (true, "--init-private=false", ""),
    ] {
        if inherited {
            fs::write(root.join(".npmrc"), "init-private=true\n").unwrap();
        }
        init(root, &["--offline", "demo", flag], true);
        let private = fs::read_to_string(root.join("private")).unwrap();
        assert_eq!(private, expected, "{flag}");
    }
    assert!(!root.join("package.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/init.js "npm init <arg> -- other-args"
// and workspaces/config/lib/set-envs.js. Only the tail belongs to create-*.
#[cfg(unix)]
#[test]
fn init_projects_fetch_and_script_preferences_into_the_initializer() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    fs::create_dir_all(modules.join("create-demo")).unwrap();
    fs::create_dir(modules.join(".bin")).unwrap();
    fs::write(
        modules.join("create-demo/package.json"),
        r#"{"name":"create-demo","version":"1.0.0","bin":{"create-demo":"cli.js"}}"#,
    )
    .unwrap();
    let bin = modules.join(".bin/create-demo");
    fs::write(
        &bin,
        "#!/bin/sh\nprintf '%s\\n' \"$npm_config_prefer_offline\" \"$npm_config_prefer_online\" \
         \"$npm_config_foreground_scripts\" \"$@\" > result\n",
    )
    .unwrap();
    fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
    for (preference, expected) in [
        ("--prefer-offline", "true\n\ntrue\n--no-prefer-online\n"),
        ("--prefer-online", "\ntrue\ntrue\n--no-prefer-online\n"),
    ] {
        let args = [
            "--offline",
            "demo",
            preference,
            "true",
            "--foreground-scripts=true",
            "--",
            "--no-prefer-online",
        ];
        init(root, &args, true);
        assert_eq!(fs::read_to_string(root.join("result")).unwrap(), expected);
    }
    assert!(!root.join("package.json").exists());
}

#[test]
fn global_prefix_and_root_are_read_only() {
    let d = tempfile::tempdir().unwrap();
    let prefix = d.path().join("global");
    for cmd in ["prefix", "root"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .args(["--prefix"])
            .arg(&prefix)
            .args(["-g", cmd])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let mut expected = prefix.clone();
        if cmd == "root" {
            if !cfg!(windows) {
                expected.push("lib");
            }
            expected.push("node_modules");
        }
        assert_eq!(
            std::path::Path::new(String::from_utf8(output.stdout).unwrap().trim()),
            expected
        );
        assert!(!prefix.exists());
    }
}

#[test]
fn init_aliases_with_leading_flags() {
    for alias in ["create", "innit"] {
        let dir = unnamed_project();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .args(["-y", alias, "--init-private", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(read(dir.path())["private"], true);
    }
}

#[test]
#[cfg(unix)]
fn scoped_initializer_workspace_uses_root_bin() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
    fs::create_dir_all(modules.join("@demo/create")).unwrap();
    fs::create_dir(modules.join(".bin")).unwrap();
    fs::write(
        modules.join("@demo/create/package.json"),
        r#"{"name":"@demo/create","version":"1.2.3","bin":{"create":"cli.js"}}"#,
    )
    .unwrap();
    let bin = modules.join(".bin/create");
    fs::write(
        &bin,
        r#"#!/bin/sh
printf '%s\n' "$npm_command" "$npm_config_init_private" "$npm_config_user_agent" "$@" > arguments
printf '{"name":"example"}' > package.json
"#,
    )
    .unwrap();
    fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
    // npm/cli 7acc3775 definitions.js expands the workspace token
    // for an explicit selection even when the root bin is reused.
    init(
        root,
        &[
            "@demo@1",
            "-w",
            "pkg/one",
            "--init-private",
            "--user-agent=sample-{workspaces}",
            "--",
            "--json",
        ],
        true,
    );
    assert_eq!(
        fs::read_to_string(root.join("pkg/one/arguments")).unwrap(),
        "init\ntrue\nsample-true\n--json\n"
    );
    assert_eq!(read(root)["workspaces"], serde_json::json!(["pkg/one"]));
}

#[test]
fn init_scoped_defaults_preserve_valid_fields_and_restore_missing_values() {
    let tmp = tempfile::tempdir().unwrap();
    let args = [
        "--init-author-name",
        "run",
        "--init-license",
        "MIT",
        "--scope",
        "team",
        "--init-type",
        "module",
        "--init-version",
        "2.3.4",
        "init",
        "--offline",
        "-y",
    ];
    for (folder, initial, version, kind) in [
        ("node-Demo.js", None, "2.3.4", "module"),
        (
            "existing",
            Some(r#"{"name":"@old/demo","version":"1.0.1","type":"commonjs"}"#),
            "1.0.1",
            "commonjs",
        ),
        (
            "repair",
            Some(r#"{"version":"invalid","name":"@old/demo","type":"","author":"","license":""}"#),
            "2.3.4",
            "module",
        ),
    ] {
        let root = tmp.path().join(folder);
        fs::create_dir(&root).unwrap();
        let file = root.join("package.json");
        let run = |mut command: Command| {
            if let Some(source) = initial {
                fs::write(&file, source).unwrap();
            }
            let output = command
                .current_dir(&root)
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .env("npm_config_update_notifier", "false")
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            (fs::read(&file).unwrap(), output.stdout)
        };
        let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
        let manifest = read(&root);
        assert_eq!(manifest["name"], "@team/demo");
        assert_eq!(manifest["version"], version);
        assert_eq!(manifest["type"], kind);
        assert_eq!(manifest["author"], "run");
        assert_eq!(manifest["license"], "MIT");
        if folder == "repair" {
            let fields = manifest.as_object().unwrap().keys().map(String::as_str);
            let keys = ["name", "type", "author", "license", "version"];
            assert!(fields.take(5).eq(keys));
        }
        let preview = serde_json::to_string_pretty(&manifest).unwrap();
        let suffix = format!("package.json:\n\n{preview}\n\n\n");
        assert!(actual.1.ends_with(suffix.as_bytes()));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            fs::remove_file(&file).unwrap();
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, run(npm), "{folder}");
        }
    }
}

// npm/cli test/lib/commands/init.js:523-602, including nopt's separated
// operands and the pre-existing root manifest used by the workspace cases.
#[test]
fn init_private_operands_and_workspace_config() {
    for (workspace, flags, expected) in [
        (false, &[] as &[&str], None),
        (false, &["--init-private", "true"], Some(true)),
        (false, &["--init-private", "false"], Some(false)),
        (false, &["--no-init-private=false"], Some(true)),
        (false, &["--no-init-private", "true"], Some(false)),
        (true, &[], None),
        (true, &["--init-private", "true"], Some(true)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let run = |mut command: Command, name: &str| {
            let root = tmp.path().join(name).join("example");
            fs::create_dir_all(&root).unwrap();
            command.args(["init", "--yes", "true", "--offline"]);
            if workspace {
                fs::write(root.join("package.json"), r#"{"name":"top-level"}"#).unwrap();
                command.args(["-w", "a"]);
            }
            let result = command
                .args(flags)
                .current_dir(&root)
                .env("HOME", &root)
                .env("USERPROFILE", &root)
                .env("npm_config_update_notifier", "false")
                .output()
                .unwrap();
            assert!(result.status.success(), "{flags:?}: {result:?}");
            let dir = if workspace { root.join("a") } else { root };
            let private = read(&dir).get("private").map(|v| v.as_bool().unwrap());
            assert_eq!(private, expected);
            fs::read(dir.join("package.json")).unwrap()
        };
        let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, run(npm, "npm"), "{flags:?}");
        }
    }
}

#[test]
fn init_uses_explicit_config_paths_and_cli_template_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("demo");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("start"),
        "init-version=1.2.3\ninit-license=ISC\ninit-type=module\n",
    )
    .unwrap();
    fs::write(root.join("test"), "init-license=MIT\ninit-version=2.0.0\n").unwrap();
    fs::write(root.join(".npmrc"), "init-version=3.0.0\n").unwrap();
    let output = init(
        &root,
        &[
            "-y",
            "--globalconfig=start",
            "--userconfig",
            "test",
            "--init-version=4.0.0",
            "--loglevel",
            "error",
        ],
        true,
    );
    let package = read(&root);
    assert_eq!(package["type"], "module");
    assert_eq!(package["license"], "MIT");
    assert_eq!(package["version"], "4.0.0");
    assert!(output.starts_with("Wrote to "));
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn init_replaces_directory_defaults_in_readdir_order_only_on_a_match() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","directories":{"custom":"src"},"main":""}"#,
    )
    .unwrap();
    fs::write(root.join("main.js"), "").unwrap();
    init(root, &["-y"], true);
    assert_eq!(read(root)["directories"]["custom"], "src");
    assert_eq!(read(root)["main"], "main.js");

    for dir in ["tests", "test", "examples", "lib", "man", "doc"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    fs::write(root.join("docs"), "").unwrap();
    init(root, &["-y"], true);
    let directories = &read(root)["directories"];
    assert_eq!(
        directories.to_string(),
        r#"{"doc":"docs","example":"examples","lib":"lib","man":"man","test":"tests"}"#
    );
}

#[test]
fn init_workspace_forwards_lock_and_link_settings_to_install() {
    for (flags, public, linked, bin) in [
        (
            ["--no-package-lock", "--bin-links=false"],
            false,
            true,
            false,
        ),
        (["--package-lock-only", "true"], true, false, false),
        (["--lockfile-version", "2"], true, true, true),
        (["--cpu", "arm64"], true, true, true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::create_dir(root.join("member")).unwrap();
        fs::write(
            root.join("member/package.json"),
            r#"{"name":"member","version":"1.0.0","bin":{"demo":"cli.js"}}"#,
        )
        .unwrap();
        fs::write(root.join("member/cli.js"), "#!/usr/bin/env node\n").unwrap();
        let mut args = vec!["-y", "-w", "member", "--offline", "--ignore-scripts"];
        args.extend(flags);
        init(root, &args, true);
        assert_eq!(root.join("package-lock.json").is_file(), public);
        assert_eq!(root.join("node_modules/member").exists(), linked);
        assert_eq!(root.join("node_modules/.bin/demo").exists(), bin);
        if flags[0] == "--lockfile-version" {
            let lock = fs::read(root.join("package-lock.json")).unwrap();
            let data: serde_json::Value = serde_json::from_slice(&lock).unwrap();
            assert_eq!(data["lockfileVersion"], 2);
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "no args -- yes" and
// workspaces/config/test/definitions/definitions.js "lockfile version".
#[test]
fn workspace_init_resets_the_configured_lockfile_version() {
    for (args, expected) in [
        (&["--no-lockfile-version"][..], 3),
        (&["--no-lockfile-version", "2"], 2),
        (&["--no-lockfile-version=2"], 2),
        (&["--lockfile-version=4", "--audit-level=high"], 1),
        (&["--lockfile-version=", "--no-audit-level"], 1),
        (&["--omit-lockfile-registry-resolved"], 1),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::write(root.join(".npmrc"), "lockfile-version=1\n").unwrap();
        let mut flags = vec!["-y", "-w", "member", "--offline", "--ignore-scripts"];
        flags.extend_from_slice(args);
        init(root, &flags, true);
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        let data: serde_json::Value = serde_json::from_slice(&lock).unwrap();
        assert_eq!(data["lockfileVersion"], expected, "{args:?}");
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "workspace init rejects
// invalid strict policy before creating files", including repeated lists.
#[test]
fn workspace_init_rejects_strict_policy_before_initializing_either_manifest() {
    for include_root in [false, true] {
        for extra in [&[][..], &["--allow-scripts="]] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let original = r#"{"name":"project","version":"1.0.0"}"#;
            let manifest = root.join("package.json");
            fs::write(&manifest, original).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .args(["init", "-y", "-w", "packages/a", "--offline"])
                .arg(format!("--include-workspace-root={include_root}"))
                .arg("--no-ignore-scripts")
                .args(["--strict-allow-scripts", "--allow-scripts=native"])
                .args(extra)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{out:?}");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains("EALLOWSCRIPTS"), "{stderr}");
            assert!(stderr.contains(r#"the "allowScripts" field"#), "{stderr}");
            assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
            assert!(!root.join("packages/a").exists());
            assert!(!root.join("package-lock.json").exists());
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js "allow-git=none",
// "allow-remote=none still blocks a user-supplied remote URL" and
// config's allow-file definition, via update-workspaces.js.
#[test]
fn workspace_init_checks_source_policies_before_fetching_dependencies() {
    for (flag, spec, code) in [
        ("--allow-git", "github:npm/npm", "EALLOWGIT"),
        ("--allow-file", "file:missing.tgz", "EALLOWFILE"),
        (
            "--allow-remote",
            "https://registry.invalid/vendor.tgz",
            "EALLOWREMOTE",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = serde_json::json!({"name":"root","dependencies":{"vendor":spec}});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args([flag, "none", "init", "-y", "-w", "member"])
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(code), "{stderr}");
        assert_eq!(read(root)["workspaces"][0], "member");
        assert_eq!(read(&root.join("member"))["name"], "member");
        assert!(!root.join("node_modules/vendor").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

// npm/cli 7acc3775 test/lib/commands/install.js "allow-directory=none
// blocks default symlink install" and "allow-directory=root permits
// top-level directory dependency" via lib/utils/update-workspaces.js.
#[test]
fn workspace_init_applies_directory_policy_after_creating_the_manifest() {
    for (flags, allowed) in [
        (&["--allow-directory=none"][..], false),
        (&["--allow-directory", "root"], true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","dependencies":{"vendor":"file:vendor"}}"#,
        )
        .unwrap();
        let vendor = root.join("vendor");
        fs::create_dir(&vendor).unwrap();
        let original = r#"{"name":"vendor","version":"1.0.0"}"#;
        fs::write(vendor.join("package.json"), original).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["init", "-y", "-w", "member"])
            .args(["--offline", "--ignore-scripts"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), allowed, "{out:?}");
        assert_eq!(read(root)["workspaces"][0], "member");
        assert_eq!(read(&root.join("member"))["name"], "member");
        assert_eq!(root.join("package-lock.json").exists(), allowed);
        assert_eq!(root.join("node_modules/vendor").exists(), allowed);
        assert_eq!(
            fs::read_to_string(vendor.join("package.json")).unwrap(),
            original
        );
        if !allowed {
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains("EALLOWDIRECTORY"), "{stderr}");
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "no args -- yes" and
// lib/utils/update-workspaces.js pass flatOptions to Arborist. The install-links
// definition packs file dependencies but leaves workspace links intact.
#[test]
fn workspace_init_applies_install_links_only_to_file_dependencies() {
    for (args, packed, installed) in [
        (&["--install-links"][..], true, true),
        (&["--no-install-links"], false, true),
        (&["--install-links", "false"], false, true),
        (&["--install-links", "--package-lock-only"], true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","dependencies":{"vendor":"file:vendor"}}"#,
        )
        .unwrap();
        fs::write(root.join(".npmrc"), format!("install-links={}\n", !packed)).unwrap();
        let source = root.join("vendor");
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("package.json"),
            r#"{"name":"vendor","version":"1.0.0"}"#,
        )
        .unwrap();
        let mut flags = vec!["-y", "-w", "member", "--offline", "--ignore-scripts"];
        flags.extend_from_slice(args);
        init(root, &flags, true);
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        let data: serde_json::Value = serde_json::from_slice(&lock).unwrap();
        let packages = &data["packages"];
        assert_eq!(packages["node_modules/member"]["link"], true, "{args:?}");
        let vendor = &packages["node_modules/vendor"];
        assert!(vendor.is_object(), "{args:?} {packages}");
        assert_eq!(vendor["link"] == true, !packed, "{args:?}");
        let dest = root.join("node_modules/vendor");
        assert_eq!(dest.exists(), installed, "{args:?}");
        if installed {
            assert_eq!(
                dest.canonicalize().unwrap() == source.canonicalize().unwrap(),
                !packed,
                "{args:?}"
            );
        }
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js skips reify when disabled.
#[test]
fn workspace_init_can_skip_install_links_without_resolving_a_missing_source() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","dependencies":{"vendor":"file:missing"}}"#,
    )
    .unwrap();
    init(
        root,
        &[
            "-y",
            "-w",
            "member",
            "--offline",
            "--install-links",
            "--no-workspaces-update",
        ],
        true,
    );
    assert_eq!(read(root)["workspaces"], serde_json::json!(["member"]));
    assert!(root.join("member/package.json").is_file());
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
}

// npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js "omit":
// do not omit what is included. update-workspaces passes those options to reify.
#[test]
fn workspace_init_preserves_repeated_omit_and_include_precedence() {
    for (args, dev, optional) in [
        (&["--omit=dev", "--omit", "optional"][..], false, false),
        (
            &["--include=dev", "--omit=dev", "--omit=optional"],
            true,
            false,
        ),
        (&["--omit=dev", "--include", "dev"], true, true),
        // npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js
        // buildOmitList folds the deprecated selectors into the same lists.
        (&["--production", "--no-optional"], false, false),
        (
            &["--production", "null", "--optional", "false"],
            true,
            false,
        ),
        (&["--omit=dev", "--no-production"], true, true),
        (&["--only=prod", "--also", "development"], true, true),
        (&["--only=prod", "--no-also"], false, true),
        (&["--production", "--dev"], true, true),
        (&["--omit=optional", "--optional"], true, true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pkg = serde_json::json!({
            "name": "root",
            "devDependencies": {"helper": "file:helper"},
            "optionalDependencies": {"extra": "file:extra"}
        });
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        for name in ["helper", "extra"] {
            let source = root.join(name);
            fs::create_dir(&source).unwrap();
            let pkg = serde_json::json!({"name":name,"version":"1.0.0"});
            fs::write(source.join("package.json"), pkg.to_string()).unwrap();
        }
        let mut flags = vec![
            "-y",
            "-w",
            "member",
            "--offline",
            "--ignore-scripts",
            "--install-links",
        ];
        flags.extend_from_slice(args);
        init(root, &flags, true);
        let modules = root.join("node_modules");
        assert!(modules.join("member").exists());
        assert_eq!(modules.join("helper").exists(), dev, "{args:?}");
        assert_eq!(modules.join("extra").exists(), optional, "{args:?}");
        let lock = fs::read(root.join("package-lock.json")).unwrap();
        let data: serde_json::Value = serde_json::from_slice(&lock).unwrap();
        for name in ["helper", "extra"] {
            assert!(data["packages"][format!("node_modules/{name}")].is_object());
        }
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js and the install-strategy
// definition. Validate the final scalar and every list entry before reify.
#[test]
fn workspace_init_validates_strategy_and_dependency_filters_once() {
    for (args, warning) in [
        (&["--install-strategy", "nested"][..], None),
        (
            &["--install-strategy=bad", "--install-strategy=hoisted"],
            None,
        ),
        (
            &["--install-strategy=private-value"],
            Some("install-strategy"),
        ),
        (&["--omit=private-value", "--omit=dev"], Some("omit")),
        (&["--include=private-value", "--silent"], None),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("npm_config_loglevel", "warn")
            .args([
                "init",
                "-y",
                "-w",
                "member",
                "--offline",
                "--ignore-scripts",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(!stderr.contains("private-value"), "{stderr}");
        match warning {
            Some(key) => {
                let message = format!("invalid config {key}=(protected)");
                assert_eq!(stderr.matches(message.as_str()).count(), 1, "{stderr}");
            }
            None => assert!(!stderr.contains("invalid config"), "{stderr}"),
        }
        assert!(root.join("node_modules/member").exists());
        assert!(root.join("package-lock.json").is_file());
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js passes engineStrict and
// force to Arborist's build-ideal-tree.js #checkEngineAndPlatform.
#[test]
fn workspace_init_checks_engines_only_when_updating_dependencies() {
    for (flags, success, installed) in [
        (&["--engine-strict"][..], false, false),
        (&["--engine-strict", "--force"], true, true),
        (&["--no-engine-strict"], true, true),
        (&["--engine-strict", "--no-workspaces-update"], true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","version":"1.0.0","engines":{"node":"<0.0.1"}}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("npm_config_engine_strict", "true")
            .args([
                "init",
                "-y",
                "-w",
                "member",
                "--offline",
                "--ignore-scripts",
            ])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{flags:?} {out:?}");
        if !success {
            assert!(String::from_utf8_lossy(&out.stderr).contains("EBADENGINE"));
        }
        // npm saves the workspace before the dependency update starts.
        assert_eq!(read(root)["workspaces"], serde_json::json!(["member"]));
        assert!(root.join("member/package.json").is_file());
        assert_eq!(root.join("node_modules/member").exists(), installed);
        assert_eq!(root.join("package-lock.json").exists(), installed);
    }
}

#[test]
fn init_workspace_root_uses_layered_configuration_and_cli_negation() {
    for include in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::write(
            root.join("start"),
            "include-workspace-root=true\ninit-version=2.3.4\nworkspaces-update=false\n",
        )
        .unwrap();
        let mut args = vec!["-y", "-w", "child", "--userconfig=start"];
        if !include {
            args.push("--no-include-workspace-root");
        }
        init(root, &args, true);
        let manifest = read(root);
        assert_eq!(manifest["version"].as_str(), include.then_some("2.3.4"));
        assert_eq!(read(&root.join("child"))["version"], "2.3.4");
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn init_discovers_project_settings_without_changing_the_output_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let child = root.join("child");
    fs::create_dir(&child).unwrap();
    fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
    fs::write(root.join(".npmrc"), "init-version=3.4.5\n").unwrap();
    fs::write(child.join(".npmrc"), "init-version=5.4.3\n").unwrap();
    fs::write(child.join("start"), "init-license=MIT\n").unwrap();
    fs::write(child.join("stop"), "init-type=module\n").unwrap();
    let args = ["-y", "--userconfig", "start", "--globalconfig=stop"];
    init(&child, &args, true);
    let manifest = read(&child);
    assert_eq!(manifest["version"], "3.4.5");
    assert_eq!(manifest["type"], "module");
    assert_eq!(manifest["license"], "MIT");
    assert_eq!(read(root), serde_json::json!({"name":"root"}));
    fs::write(child.join("package.json"), "{}").unwrap();
    init(&child, &args, true);
    assert_eq!(read(&child)["version"], "5.4.3");
}

#[test]
fn init_workspaces_switch_does_not_rewrite_unselected_members() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("child");
    fs::create_dir(&member).unwrap();
    let project = r#"{"name":"root","workspaces":["child"]}"#;
    let original = r#"{"name":"child"}"#;
    fs::write(root.join("package.json"), project).unwrap();
    fs::write(member.join("package.json"), original).unwrap();
    assert_eq!(init(root, &["-y", "--workspaces"], true), "");
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        project
    );
    init(root, &["-y", "--no-workspaces", "-w", "new"], false);
    assert!(!root.join("new").exists());
    init(root, &["-y", "--ws", "--include-workspace-root"], true);
    assert_eq!(read(root)["version"], "1.0.0");
    assert_eq!(
        fs::read_to_string(member.join("package.json")).unwrap(),
        original
    );
    assert!(!root.join("node_modules").exists());
}

#[test]
fn init_force_uses_the_effective_log_level_and_cli_negation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("demo");
    fs::create_dir(&root).unwrap();
    for (flags, warn) in [
        (&["-f"][..], true),
        (&["--force", "--silent"][..], false),
        (&["-y", "--no-force"][..], false),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("npm_config_force", "true")
            .env("npm_config_loglevel", "warn")
            .arg("init")
            .args(flags)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(output.stdout.starts_with(b"Wrote to "));
        let expected = if warn {
            "mod warn using --force Recommended protections disabled.\n"
        } else {
            ""
        };
        assert_eq!(String::from_utf8(output.stderr).unwrap(), expected);
    }
}

#[test]
fn unknown_init_flag_fails_before_manifest_creation_without_exposing_its_value() {
    let tmp = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .args(["--unknown-cli-demo=opaque", "create", "-y", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EUNKNOWNCONFIG");
    assert!(!report.to_string().contains("opaque"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("opaque"));
    assert!(!tmp.path().join("package.json").exists());
}

// npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a lib/commands/init.js
// execWorkspaces resolves -w against localPrefix, while template uses cwd.
#[test]
fn nested_workspace_init_keeps_template_and_project_paths_distinct() {
    for include in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("nested");
        fs::create_dir(&child).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(root.join(".npmrc"), "init-version=2.3.4\n").unwrap();
        fs::write(child.join("start"), "init-license=MIT\n").unwrap();
        let mut args = vec![
            "-y",
            "-w",
            "packages/a",
            "--offline",
            "--ignore-scripts",
            "--userconfig=start",
        ];
        if include {
            args.push("--include-workspace-root");
        }
        init(&child, &args, true);
        assert_eq!(child.join("package.json").exists(), include);
        assert!(!child.join("packages").exists());
        assert!(!child.join("package-lock.json").exists());
        assert!(!child.join("node_modules").exists());
        if include {
            assert_eq!(read(&child)["version"], "2.3.4");
        }
        let member = read(&root.join("packages/a"));
        assert_eq!(member["version"], "2.3.4");
        assert_eq!(member["license"], "MIT");
        assert_eq!(
            read(root),
            serde_json::json!({"name":"root","version":"1.0.0","workspaces":["packages/a"]})
        );
        let lock: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("package-lock.json")).unwrap()).unwrap();
        assert_eq!(lock["packages"]["node_modules/a"]["resolved"], "packages/a");
        assert_eq!(lock["packages"]["node_modules/a"]["link"], true);
        assert!(root.join("node_modules/a").is_symlink());
    }
}

#[test]
fn init_from_member_adds_workspace_to_owning_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/old");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    let original = r#"{"name":"old","version":"1.0.0"}"#;
    fs::write(member.join("package.json"), original).unwrap();
    init(
        &member,
        &["-y", "-w", "modules/next", "--no-workspaces-update"],
        true,
    );
    assert_eq!(read(&root.join("modules/next"))["name"], "next");
    assert_eq!(
        read(root)["workspaces"],
        serde_json::json!(["packages/*", "modules/next"])
    );
    assert!(!member.join("modules").exists());
    assert_eq!(
        fs::read_to_string(member.join("package.json")).unwrap(),
        original
    );
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli 7acc3775 test/lib/commands/init.js "bad package.json when
// setting workspace": parse errors precede creation, unlike invalid patterns.
#[test]
fn invalid_owner_json_does_not_create_a_workspace_or_warn_of_a_missing_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    fs::write(&file, "{{{{").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["init", "-y", "--offline", "-w", "packages/a"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("EJSONPARSE"), "{stderr}");
    assert!(!stderr.contains("Missing package.json"), "{stderr}");
    assert_eq!(fs::read_to_string(file).unwrap(), "{{{{");
    assert!(!root.join("packages").exists());
    assert!(!root.join("package-lock.json").exists());
}

// npm/cli test/lib/commands/init.js: missing top-level package.json.
#[test]
fn missing_workspace_root_reports_the_uncreated_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["init", "-y", "-w", "packages/a"])
        .args(["--json", "--loglevel=error"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(!root.join("packages").exists());
    assert!(!root.join("package.json").exists());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    let summary = report["error"]["summary"].as_str().unwrap();
    assert!(summary.starts_with("Could not read package.json: Error: ENOENT:"));
    assert!(summary.ends_with("package.json'"));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!err.contains("mod warn init"), "{err}");
    assert!(err.contains("mod error syscall open"), "{err}");
}

// npm/cli 7acc3775 workspaces/config/lib/index.js loadLocalPrefix uses
// the path resolved by nopt, even when an explicit path operand was empty.
#[test]
fn empty_init_prefix_keeps_workspace_creation_in_the_current_directory() {
    for options in [
        &["--prefix", "", "init"][..],
        &["init", "--prefix="],
        &["create", "-C", ""],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path();
        let child = parent.join("child");
        fs::create_dir(&child).unwrap();
        let original = r#"{"name":"parent"}"#;
        fs::write(parent.join("package.json"), original).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&child)
            .env("HOME", parent)
            .env("USERPROFILE", parent)
            .args(options)
            .args(["-y", "-w", "member", "--include-workspace-root"])
            .args(["--offline", "--no-workspaces-update"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{options:?} {out:?}");
        assert_eq!(read(&child)["workspaces"], serde_json::json!(["member"]));
        assert_eq!(read(&child.join("member"))["name"], "member");
        let after = fs::read_to_string(parent.join("package.json")).unwrap();
        assert_eq!(after, original);
        assert!(!parent.join("member").exists());
        assert!(!child.join("package-lock.json").exists());
    }
}

// npm/cli@7acc3775 lib/commands/init.js uses process.cwd() for template()
// even when --prefix changes the config source and workspace destination.
#[test]
fn explicit_init_prefix_selects_project_without_moving_template() {
    for options in [
        &["--prefix", "../project", "init"][..],
        &["create", "-C", "../project"],
        &["init", "--prefix=../project"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let invocation = tmp.path().join("invocation");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&invocation).unwrap();
        fs::write(project.join("package.json"), r#"{"name":"root"}"#).unwrap();
        fs::write(project.join(".npmrc"), "init-version=2.3.4\n").unwrap();
        fs::write(invocation.join("start"), "init-license=MIT\n").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&invocation)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(options)
            .args(["-y", "-w", "packages/a", "--include-workspace-root"])
            .args(["--offline", "--ignore-scripts", "--userconfig=start"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{options:?}: {output:?}");
        assert_eq!(read(&invocation)["name"], "invocation");
        for dir in [&invocation, &project.join("packages/a")] {
            let pkg = read(dir);
            assert_eq!(pkg["version"], "2.3.4");
            assert_eq!(pkg["license"], "MIT");
        }
        assert_eq!(
            read(&project),
            serde_json::json!({"name":"root","workspaces":["packages/a"]})
        );
        assert!(project.join("package-lock.json").is_file());
        assert!(project.join("node_modules/a").is_symlink());
        for name in ["packages", "package-lock.json", "node_modules"] {
            assert!(!invocation.join(name).exists());
        }
    }
}

#[test]
fn ordinary_init_does_not_create_or_require_prefix_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let invocation = tmp.path().join("invocation");
    fs::create_dir(&invocation).unwrap();
    init(&invocation, &["-C", "../absent", "-y", "--offline"], true);
    assert_eq!(read(&invocation)["name"], "invocation");
    assert!(!tmp.path().join("absent").exists());
}

// npm/cli@7acc3775 lib/npm.js and lib/commands/init.js:
// Init.ignoreImplicitWorkspace is false. A nested cwd belongs to its member.
#[test]
fn nested_init_uses_implicit_member_unless_workspaces_are_disabled() {
    for (extra, member_init, cwd_init, update) in [
        (&[][..], true, false, true),
        (
            &["--include-workspace-root", "--no-workspaces-update"],
            true,
            true,
            false,
        ),
        (&["--no-workspaces"], false, true, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let member = root.join("packages/a");
        let nested = member.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let project = r#"{"name":"root","workspaces":["packages/*"]}"#;
        fs::write(root.join("package.json"), project).unwrap();
        fs::write(root.join(".npmrc"), "init-license=MIT\n").unwrap();
        fs::write(
            member.join("package.json"),
            r#"{"name":"a","version":"1.0.0"}"#,
        )
        .unwrap();
        let mut args = vec!["-y", "--offline", "--ignore-scripts"];
        args.extend_from_slice(extra);
        init(&nested, &args, true);
        let manifest = read(&member);
        assert_eq!(manifest["license"].as_str(), member_init.then_some("MIT"));
        assert_eq!(nested.join("package.json").exists(), cwd_init);
        if cwd_init {
            assert_eq!(read(&nested)["name"], "nested");
        }
        let saved = fs::read_to_string(root.join("package.json")).unwrap();
        assert_eq!(saved, project);
        assert_eq!(root.join("package-lock.json").exists(), update);
        assert_eq!(root.join("node_modules/a").is_symlink(), update);
        assert!(!member.join("package-lock.json").exists());
        assert!(!nested.join("package-lock.json").exists());
    }
}

// npm/cli@7acc3775 node_modules/init-package-json/lib/default-input.js.
// Empty strings prompt again, but an existing empty scripts object is truthy.
#[test]
fn interactive_init_reprompts_empty_template_fields_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"edited","version":"1.0.0","description":"","main":"","scripts":{},
            "repository":"","keywords":"","license":"MIT"}"#,
    )
    .unwrap();
    let cfg = modpkg_config::Config::load(root).unwrap();
    let mut prompts = Vec::new();
    let pkg = modpkg_init_package_json::prepare(root, &cfg, true, |label, _| {
        prompts.push(label.to_owned());
        Ok(match label {
            "description" => "New description".into(),
            "entry point" => "main.cjs".into(),
            "keywords" => "first,second".into(),
            _ => String::new(),
        })
    })
    .unwrap();
    assert_eq!(
        prompts,
        [
            "package name",
            "version",
            "description",
            "entry point",
            "git repository",
            "keywords",
            "author",
            "license",
            "type",
        ]
    );
    assert_eq!(pkg.content["description"], "New description");
    assert_eq!(pkg.content["main"], "main.cjs");
    let keywords = serde_json::json!(["first", "second"]);
    assert_eq!(pkg.content["keywords"], keywords);
    assert_eq!(pkg.content["scripts"], serde_json::json!({}));
}

#[test]
fn init_preserves_explicit_null_private_while_repairing_falsy_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","description":false,"keywords":0,"private":null,"license":false}"#,
    )
    .unwrap();
    let flags = ["-y", "--offline", "--init-private", "--init-license=MIT"];
    init(root, &flags, true);
    let pkg = read(root);
    assert_eq!(pkg.get("private"), Some(&serde_json::Value::Null));
    assert_eq!(pkg["description"], "");
    assert_eq!(pkg["keywords"], serde_json::json!([]));
    assert_eq!(pkg["license"], "MIT");
}

// npm/init-package-json test/license.js and lib/default-input.js. An empty
// answer still validates an existing license before advancing to type.
#[test]
fn interactive_init_validates_defaults_and_normalizes_the_accepted_version() {
    use std::{io::Write, process::Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"bad","license":"Apache"}"#,
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["init", "--offline"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Bad Name\n\nbad\nv1.2.3+meta\n  hello  \n\n\n\n\n\n\nMIT\n\nyes\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains(concat!(
        "package name: (app) Sorry, name can only contain URL-friendly characters and ",
        "name can no longer contain capital letters.\n",
        "package name: (app) version: (1.0.0) Invalid version: \"bad\"\n",
        "version: (1.0.0) description: "
    )));
    assert!(text.contains(concat!(
        "license: (Apache) License should be a valid SPDX license expression\n",
        "license: (Apache) type: (commonjs) "
    )));
    assert_eq!(text.matches("version: (1.0.0)").count(), 2);
    assert_eq!(text.matches("license: (Apache)").count(), 2);
    assert!(text.contains("test command: git repository: "));
    let pkg = read(root);
    assert_eq!(pkg["version"], "1.2.3");
    assert_eq!(pkg["description"], "  hello  ");
    assert!(pkg.get("keywords").is_none());
    assert_eq!(pkg["license"], "MIT");
    assert_eq!(pkg["type"], "commonjs");
}

// npm/cli test/lib/commands/init.js "npm init tgz" and execCreate.
#[test]
fn init_rejects_tarball_with_one_json_summary_and_npx_guidance() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["init", "something.tgz", "--offline", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let summary = concat!(
        "Unrecognized initializer: something.tgz\n",
        "For more package binary executing power check out `npx`:\n",
        "https://docs.npmjs.com/cli/commands/npx"
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report,
        serde_json::json!({"error":{"code":"EUNSUPPORTED","summary":summary,"detail":""}})
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    let message = summary.replace('\n', "\nmod error ");
    assert!(
        stderr.contains(&format!(
            "mod error code EUNSUPPORTED\nmod error {message}\n"
        )),
        "{stderr}"
    );
    assert!(!root.join("package.json").exists());
}

// npm/cli 7acc3775 lib/npm.js execCommandClass checks the local prefix
// before lib/commands/init.js creates a template or workspace directory.
#[test]
fn init_checks_owner_developer_engines_before_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let owner = r#"{"name":"root","devEngines":{"runtime":{"name":"node","version":"0.0.1"}}}"#;
    let manifest = root.join("package.json");
    fs::write(&manifest, owner).unwrap();
    let invoke = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["init", "-y", "--offline", "--ignore-scripts", "--no-audit"])
            .args(extra)
            .output()
            .unwrap()
    };
    for args in [
        &[][..],
        &["-w", "member"],
        &["-w", "member", "--no-workspaces-update"],
    ] {
        let out = invoke(args);
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("EBADDEVENGINES"), "{stderr}");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), owner);
        assert!(!root.join("member").exists());
        assert!(!root.join("package-lock.json").exists());
    }
    let out = invoke(&["-w", "member", "--force"]);
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let intro = "The developer of this package has specified";
    assert_eq!(stderr.matches(intro).count(), 1, "{stderr}");
    assert!(root.join("member/package.json").is_file());
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js and the plain
// String definitions in workspaces/config/lib/definitions/definitions.js.
#[test]
fn negated_init_text_options_are_saved_as_strings() {
    let tmp = unnamed_project();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "init-author-name=Owner\ninit-author-email=owner@example.org\ninit-license=MIT\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["init", "-y", "--offline", "--no-init-author-name"])
        .args(["--no-init-author-email", "--no-init-license=true"])
        .args(["--no-init-type", "false", "--no-init-private"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let bytes = fs::read(root.join("package.json")).unwrap();
    let pkg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pkg["author"], "false <false>");
    assert_eq!(pkg["license"], "false");
    assert_eq!(pkg["type"], "true");
    assert_eq!(pkg["private"], false);
}

// npm/cli 7acc3775 workspaces/config/lib/index.js invalidHandler
// distinguishes a negated option from the literal string "false".
#[test]
fn invalid_negated_init_values_warn_and_preserve_lower_layers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::write(
        root.join(".npmrc"),
        "init-version=3.2.1\ninit-author-name=Owner\ninit-author-url=https://example.org\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["--no-init-version", "init", "-y", "--offline"])
        .args(["--no-init-author-url", "false"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    for expected in ["init-version=false set in", "init-author-url=true set in"] {
        assert!(stderr.contains(expected), "{stderr}");
    }
    let bytes = fs::read(root.join("package.json")).unwrap();
    let pkg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pkg["version"], "3.2.1");
    assert_eq!(pkg["author"], "Owner (https://example.org/)");
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js
// getName uses a fallback only when the original name is falsy.
#[test]
fn init_preserves_a_truthy_non_string_name_on_input_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Example");
    fs::create_dir(&root).unwrap();
    let file = root.join("package.json");
    for name in ["true", "7", "[]", "{}", "false", "0", "null", "\"\""] {
        let original = format!("{{\"name\":{name},\"private\":true}}\n");
        fs::write(&file, &original).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(["init", "--yes", "--offline"])
            .output()
            .unwrap();
        if matches!(name, "true" | "7" | "[]" | "{}") {
            assert!(!out.status.success(), "{name}: {out:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("rawName.replace is not a function"), "{err}");
            assert_eq!(fs::read_to_string(&file).unwrap(), original);
        } else {
            assert!(out.status.success(), "{name}: {out:?}");
            let bytes = fs::read(&file).unwrap();
            let pkg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(pkg["name"], "example");
            assert_eq!(pkg["private"], true);
        }
    }
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js
// getName uses npa's scope and package name, then normalizeData validates it.
#[test]
fn scoped_init_replaces_only_a_parsed_scope_without_discarding_path_segments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    for name in ["@old/demo@beta", "@old/demo@1", "@old/demo", "demo"] {
        let pkg = serde_json::json!({"name":name,"version":"1.0.0"});
        fs::write(&file, pkg.to_string()).unwrap();
        init(root, &["--yes", "--scope=team"], true);
        assert_eq!(read(root)["name"], "@team/demo");
    }
    for name in ["foo/bar", "@old/foo/bar"] {
        let pkg = serde_json::json!({"name":name,"version":"1.0.0"}).to_string();
        fs::write(&file, &pkg).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["init", "--yes", "--scope=team"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        let expected = format!("Invalid name: \"@team/{name}\"");
        assert!(error.contains(&expected), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), pkg);
    }
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js:
// authorName is interpolated even when null. Email and URL choose aliases
// by JS truthiness before stringifyPerson normalizes the resulting string.
#[test]
fn init_preserves_author_template_coercion_and_reports_invalid_fields() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("package.json");
    let aliases = json!({"name":null,"mail":"a@b","web":"u"});
    let arrays = json!({"name":["one","two"],"email":[],"mail":"n","web":"u"});
    for (author, expected) in [
        (json!({"name":3,"email":4,"url":true}), "3 <4> (true)"),
        (aliases, "null <a@b> (u)"),
        (arrays, "one,two (u)"),
        (json!(true), "undefined"),
        (json!(["one", "two"]), "undefined"),
    ] {
        let pkg = json!({"name":"demo","author":author});
        fs::write(&file, pkg.to_string()).unwrap();
        init(root, &["-y"], true);
        assert_eq!(read(root)["author"], expected);
    }

    let before = r#"{"name":"demo","author":{"name":{"toString":"bad"}}}"#;
    fs::write(&file, before).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["init", "-y"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("Cannot convert object to primitive value"));
    assert_eq!(fs::read_to_string(file).unwrap(), before);
}

// npm/cli 7acc3775 node_modules/nopt/lib/type-defs.js validateUrl and
// workspaces/config/lib/index.js nopt.clean use WHATWG URL serialization.
#[test]
fn init_author_urls_use_the_normalized_href_from_each_config_source() {
    let raw = "HTTPS://EXAMPLE.ORG:443/a/../b?q=hello world";
    for source in ["cli", "dotted", "env", "project"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("demo");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("package.json"), r#"{"name":"demo"}"#).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(&root)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(["init", "--yes", "--init-author-name=Owner"]);
        match source {
            "cli" => {
                cmd.args(["--init-author-url", raw]);
            }
            "dotted" => {
                cmd.arg(format!("--init.author.url={raw}"));
            }
            "env" => {
                cmd.env("npm_config_init_author_url", raw);
            }
            _ => {
                fs::write(root.join(".npmrc"), format!("init-author-url={raw}\n")).unwrap();
            }
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{source}: {out:?}");
        let expected = "Owner (https://example.org/b?q=hello%20world)";
        assert_eq!(read(&root)["author"], expected, "{source}");
    }
}

// npm/cli 7acc3775 test/lib/base-cmd.js "validateCli warns (does not throw)
// for unknown file configs" and its strict-npmrc and loglevel variants.
// lib/commands/init.js invokes update-workspaces.js without a second dispatch.
#[test]
fn workspace_update_reports_unknown_project_settings_once() {
    for (flag, count, success) in [
        ("--loglevel=warn", 1, true),
        ("--loglevel=error", 0, true),
        ("--strict-npmrc", 1, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let original = r#"{"name":"root"}"#;
        fs::write(root.join("package.json"), original).unwrap();
        fs::write(root.join(".npmrc"), "unknown-init-key=private-value\n").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("npm_config_loglevel", "warn")
            .args(["init", "-y", "-w", "member", "--offline", flag])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{flag}: {out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            stderr.matches("unknown-init-key").count(),
            count,
            "{stderr}"
        );
        assert!(!stderr.contains("private-value"), "{stderr}");
        assert_eq!(root.join("member/package.json").exists(), success);
        assert_eq!(root.join("package-lock.json").exists(), success);
        if !success {
            assert!(stderr.contains("EUNKNOWNCONFIG"), "{stderr}");
            let manifest = fs::read_to_string(root.join("package.json")).unwrap();
            assert_eq!(manifest, original);
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/init.js "classic npm init -y" and
// "user-set init-private IS forwarded when false", with leading operands.
#[test]
fn leading_answers_and_private_values_are_not_initializer_names() {
    for (answer, value, alias, private) in [
        ("--yes", "true", "init", "true"),
        ("--no-yes", "false", "create", "false"),
        ("-n", "false", "innit", "true"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("demo");
        fs::create_dir(&root).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .env("HOME", &root)
            .env("USERPROFILE", &root)
            .env("npm_config_offline", "true")
            .args([answer, value, "--init-private", private, alias])
            .output()
            .unwrap();
        assert!(out.status.success(), "{alias}: {out:?}");
        let pkg = read(&root);
        assert_eq!(pkg["name"], "demo");
        assert_eq!(pkg["private"], private == "true");
        assert!(!root.join("node_modules").exists());
    }
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js
// getConfig and workspaces/config/lib/type-defs.js validateSemver.
#[test]
fn init_compares_the_dotted_version_with_its_normalized_default() {
    for (dotted, expected) in [
        ("1.0.0", "3.2.1"),
        ("v1.0.0", "3.2.1"),
        ("1.0.0+build", "3.2.1"),
        ("2.0.0", "2.0.0"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("demo");
        fs::create_dir(&root).unwrap();
        fs::write(root.join(".npmrc"), "init.version=4.0.0\n").unwrap();
        let args = ["-y", "--init.version", dotted, "--init-version=3.2.1"];
        init(&root, &args, true);
        assert_eq!(read(&root)["version"], expected, "{dotted}");
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("demo");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("user.rc"), "init.version=2.0.0\n").unwrap();
    fs::write(root.join(".npmrc"), "init.version=invalid\n").unwrap();
    let args = ["-y", "--userconfig=user.rc", "--init-version=3.2.1"];
    init(&root, &args, true);
    assert_eq!(read(&root)["version"], "2.0.0");
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js, nopt's
// validateBoolean and init-package-json/lib/default-input.js getConfig.
#[test]
fn init_private_coerces_npmrc_values_before_applying_the_explicit_option_gate() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (config, expected) in [
        ("init-private=", Some(true)),
        ("init-private=0", Some(false)),
        ("init-private=-0.0", Some(false)),
        ("init-private=1", Some(true)),
        ("init-private=null", Some(false)),
        ("init-private=no", Some(true)),
        ("init.private=true", None),
        ("init.private=true\ninit-private=false", Some(true)),
        ("init.private=false\ninit-private=true", Some(true)),
    ] {
        fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
        fs::write(root.join(".npmrc"), config).unwrap();
        init(root, &["-y", "--offline"], true);
        let pkg = read(root);
        let expected = expected.map(serde_json::Value::Bool);
        assert_eq!(pkg.get("private"), expected.as_ref(), "{config}");
    }
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js allows
// '' or a URL for both spellings; default-input.js prefers the dotted URL.
#[test]
fn invalid_init_author_urls_expose_inherited_settings_but_empty_values_reset() {
    let inherited = "Owner (https://user.example/)";
    let dashed = "Owner (https://dash.example/)";
    let dot = "Owner (https://dot.example/)";
    for (user, project, expected) in [
        ("init-author-url", "init-author-url=bad", inherited),
        ("init-author-url", "init.author.url=bad", inherited),
        ("init-author-url", "init-author-url=", "Owner"),
        ("init.author.url", "init.author.url=bad", inherited),
        ("init.author.url", "init.author.url=", "Owner"),
        (
            "init-author-url",
            "init.author.url=bad\ninit-author-url=https://Dash.Example",
            dashed,
        ),
        (
            "init-author-url",
            "init.author.url=https://Dot.Example\ninit-author-url=https://Dash.Example",
            dot,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("demo");
        fs::create_dir(&root).unwrap();
        let config = format!("{user}=https://User.Example\n");
        fs::write(root.join("user.rc"), config).unwrap();
        fs::write(root.join(".npmrc"), project).unwrap();
        let args = ["-y", "--userconfig=user.rc", "--init-author-name=Owner"];
        init(&root, &args, true);
        assert_eq!(read(&root)["author"], expected, "{user}: {project}");
    }
}

// npm/cli 7acc3775 node_modules/nopt/lib/nopt-lib.js String lookahead.
// A literal separator supplies true and is not an initializer argument.
#[test]
fn init_strings_read_true_before_a_separator() {
    for (flag, field) in [
        ("--init-type", "type"),
        ("--init-license", "license"),
        ("--init-author-name", "author"),
        ("--init.author.name", "author"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
        init(root, &["-y", "--offline", flag, "--"], true);
        assert_eq!(read(root)[field], "true", "{flag}");
    }
}

// npm/cli 7acc3775 init-package-json/lib/default-input.js getName and
// @npmcli/package-json/lib/normalize.js fixNameField in normalizeData.
#[test]
fn init_yes_validates_inferred_names_before_writing_the_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    for (folder, name) in [
        (".demo", ".demo"),
        ("node-.Demo.js", ".demo"),
        ("favicon.ico", "favicon.ico"),
        ("app@1", "app@1"),
    ] {
        let root = tmp.path().join(folder);
        fs::create_dir(&root).unwrap();
        let file = root.join("package.json");
        for original in [None, Some(r#"{"private":true}"#)] {
            if let Some(text) = original {
                fs::write(&file, text).unwrap();
            }
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(&root)
                .env("HOME", &root)
                .env("USERPROFILE", &root)
                .args(["init", "-y", "--offline", "--json", "--silent"])
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let expected = format!("Invalid name: \"{name}\"");
            assert_eq!(result["error"]["summary"], expected);
            assert_eq!(fs::read_to_string(&file).ok().as_deref(), original);
        }
        fs::write(&file, r#"{"name":"valid"}"#).unwrap();
        init(&root, &["-y", "--offline"], true);
        assert_eq!(read(&root)["name"], "valid");
    }
}

// npm/init-package-json v9.0.0 lib/init-package-json.js applies normalizeData
// to custom input as well as to the built-in default-input.js answers.
#[test]
fn custom_init_answers_share_name_and_version_normalization() {
    use modpkg_init_package_json::prepare_with_input;
    use serde_json::json;

    let tmp = unnamed_project();
    let root = tmp.path();
    let prepare = |answers| prepare_with_input(root, |_, _| Ok(answers));
    let empty = prepare(json!({})).unwrap();
    assert_eq!(empty.content["name"], "");
    assert_eq!(empty.content["version"], "");

    let pkg = prepare(json!({"name":" Hello ","version":"01.02.03"})).unwrap();
    assert_eq!(pkg.content["name"], "Hello");
    assert_eq!(pkg.content["version"], "1.2.3");
    for (answers, expected) in [
        (json!({"name":".bad"}), r#"Invalid name: ".bad""#),
        (json!({"name":1}), "name field must be a string."),
        (json!({"version":"no"}), r#"Invalid version: "no""#),
    ] {
        let error = prepare(answers).unwrap_err();
        assert_eq!(error, expected);
    }
    assert!(!root.join("package.json").exists());
}

// npm/init-package-json v9.0.0 lib/init-package-json.js restores the
// provider's description, preserving null separately from an absent field.
#[test]
fn custom_init_description_follows_manifest_and_readme_inference() {
    use modpkg_init_package_json::prepare_with_input;
    use serde_json::json;

    let tmp = unnamed_project();
    let root = tmp.path();
    let path = root.join("package.json");
    let prepare = |answers| prepare_with_input(root, |_, _| Ok(answers)).unwrap().content;
    fs::write(&path, r#"{"description":""}"#).unwrap();
    assert!(prepare(json!({})).get("description").is_none());
    for answer in [json!(null), json!(false), json!(123), json!("")] {
        let pkg = prepare(json!({"description":answer}));
        assert_eq!(pkg.get("description"), Some(&answer));
    }
    fs::write(&path, r#"{"description":"before"}"#).unwrap();
    let existing = prepare(json!({"description":null}));
    assert_eq!(existing["description"], "before");

    fs::write(&path, "{}").unwrap();
    fs::write(root.join("README.md"), "# app\n\nRead me!").unwrap();
    let pkg = prepare(json!({"description":""}));
    assert_eq!(pkg["description"], "Read me!");
    assert_eq!(fs::read_to_string(path).unwrap(), "{}");
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js and
// init-package-json/lib/default-input.js preserve NEL in template values.
#[test]
fn init_template_strings_follow_ecmascript_whitespace() {
    let tmp = unnamed_project();
    let root = tmp.path();
    init(
        root,
        &[
            "-y",
            "--offline",
            "--init-type=\u{85}module\u{85}",
            "--init-license=\u{feff}MIT\u{feff}",
        ],
        true,
    );
    let pkg = read(root);
    assert_eq!(pkg["type"], "\u{85}module\u{85}");
    assert_eq!(pkg["license"], "MIT");
}

// npm/cli 7acc3775 test/lib/commands/init.js, "missing top-level package.json
// when setting workspace". The init warning uses the stderr color setting.
#[test]
fn missing_workspace_owner_obeys_warning_color_and_loglevel() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94minit\x1b[39m";
    let warning = format!("{prefix} Missing package.json. Try with `--include-workspace-root`.");
    for level in ["warn", "error"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["init", "-y", "-w", "member"])
            .arg("--omit=private-value")
            .args(["--color=always", "--loglevel"])
            .arg(level)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("ENOENT"), "{err}");
        assert_eq!(err.contains(&warning), level == "warn", "{err}");
        let invalid = "\x1b[94minvalid config\x1b[39m omit=(protected)";
        assert_eq!(err.contains(invalid), level == "warn", "{err}");
        assert!(!root.join("member").exists());
        assert!(!root.join("package.json").exists());
    }
}

// npm/cli@7acc3775 workspaces/config definitions.js workspaces is nullable.
// A reset overrides the project's false without consuming an initializer.
#[test]
fn init_workspace_null_resets_the_project_switch_before_creating_members() {
    for reset in [
        &["--workspaces=null"][..],
        &["--no-workspaces", "null"],
        &["--workspaces", "null"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let owner = r#"{"name":"owner","version":"1.0.0"}"#;
        fs::write(root.join("package.json"), owner).unwrap();
        fs::write(root.join(".npmrc"), "workspaces=false\n").unwrap();
        let mut args = vec!["-y", "-w", "child", "--no-workspaces-update"];
        init(root, &args, false);
        assert!(!root.join("child").exists());
        args.extend_from_slice(reset);
        init(root, &args, true);
        assert_eq!(read(root)["workspaces"], serde_json::json!(["child"]));
        assert_eq!(read(&root.join("child"))["name"], "child");
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
    }
}
