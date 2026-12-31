//! Local comparison cases from npm/cli test/lib/commands/diff.js.
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn local_sources_and_ignored_secrets() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for name in ["before", "after"] {
        let path = root.join(name);
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(
            path.join("package.json"),
            r#"{"name":"demo","version":"1.0.0","scripts":{"prepare":"exit 9"}}"#,
        )
        .unwrap();
        fs::write(path.join("src/demo.js"), format!("{name}\n")).unwrap();
        fs::write(
            path.join(".npmrc"),
            format!("_authToken=fixture-secret-{name}"),
        )
        .unwrap();
        fs::write(path.join(".npmignore"), ".env\nsrc/secret\n").unwrap();
        for file in [".env", "src/secret"] {
            fs::write(path.join(file), format!("fixture-secret-{name}")).unwrap()
        }
    }
    let patch = run(
        root,
        &[
            "diff",
            "--diff=./before",
            "--diff",
            "./after",
            "--diff-no-prefix",
        ],
        true,
    );
    assert!(patch.contains("diff --git src/demo.js src/demo.js"));
    assert!(patch.contains("-before\n+after"));
    assert!(!patch.contains("secret"));
    assert!(!patch.contains(".npmrc"));
    let result = run(
        root,
        &[
            "diff",
            "--diff=./before",
            "--diff=./after",
            "--diff-name-only",
            "*.js",
        ],
        true,
    );
    assert_eq!(result.trim(), "src/demo.js");
    run(root, &["pack", "./before", "--ignore-scripts"], true);
    let patch2 = run(
        root,
        &[
            "diff",
            "--diff=demo-1.0.0.tgz",
            "--diff=./after",
            "--diff-no-prefix",
        ],
        true,
    );
    assert_eq!(patch, patch2);
    run(
        root,
        &["diff", "--diff=./before", "--diff=./after", "--diff=."],
        false,
    );
}

#[test]
fn single_spec_compares_to_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("old")).unwrap();
    for dir in [root.to_owned(), root.join("old")] {
        fs::write(
            dir.join("package.json"),
            r#"{"name":"example","version":"1.0.0","files":["index.js"]}"#,
        )
        .unwrap();
    }
    fs::write(root.join("index.js"), "added\n").unwrap();
    let out = run(
        root,
        &[
            "diff",
            "--diff=./old",
            "--diff-src-prefix=before/",
            "--diff-dst-prefix=after/",
        ],
        true,
    );
    assert!(out.contains("diff --git before/index.js after/index.js"));
    assert!(out.contains("new file mode 100644"));
}

// npm/cli test/lib/commands/diff.js uses a registry mock. Reproduce its
// package contents on disk so these snapshots stay independent of a network.
fn versions() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for version in ["2.0.0", "3.0.0"] {
        let root = dir.path().join(version);
        fs::create_dir(&root).unwrap();
        let code = (0..50)
            .map(|i| {
                if i == 20 {
                    format!("20{version}")
                } else {
                    i.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(root.join("index.js"), code).unwrap();
        fs::write(
            root.join("package.json"),
            format!("{{\n  \"name\": \"bar\",\n  \"version\": \"{version}\"\n}}\n"),
        )
        .unwrap();
    }
    dir
}

#[test]
fn name_only_snapshot() {
    let dir = versions();
    assert_eq!(
        run(
            dir.path(),
            &[
                "diff",
                "--diff=./2.0.0",
                "--diff=./3.0.0",
                "--diff-name-only"
            ],
            true
        ),
        "index.js\npackage.json\n"
    );
}

#[test]
fn diff_options_snapshot() {
    let dir = versions();
    let out = run(
        dir.path(),
        &[
            "diff",
            "--diff=./2.0.0",
            "--diff=./3.0.0",
            "--diff-unified=5",
            "--diff-ignore-all-space",
            "--diff-dst-prefix=foo/",
            "--diff-src-prefix=bar/",
            "--diff-text",
        ],
        true,
    );
    assert_eq!(out, include_str!("fixtures/diff-options.txt"));
}

#[test]
fn too_many_diff_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["diff", "--diff=a", "--diff=b", "--diff=c"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Can't use more than two --diff arguments.")
    );
}

#[test]
fn color_and_text_switches() {
    let dir = versions();
    let opts = ["diff", "--diff=./2.0.0", "--diff=./3.0.0"];
    let plain = run(
        dir.path(),
        &[&opts[..], &["--diff-text", "--no-color"]].concat(),
        true,
    );
    assert_eq!(
        plain,
        run(
            dir.path(),
            &[&opts[..], &["-a", "--color=false"]].concat(),
            true
        )
    );
    assert!(!plain.contains('\x1b'));
    let colored = run(dir.path(), &[&opts[..], &["--color=always"]].concat(), true);
    assert!(colored.contains("\x1b["), "{colored:?}");
}

#[test]
fn diff_switches_and_operands_work_before_or_after_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["before", "after"] {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("package.json"),
            r#"{"name":"demo","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(path.join("demo.js"), format!("{name}\n")).unwrap();
    }
    let compare = |extra: &[&str]| {
        let mut args = vec!["--diff", "./before", "--diff", "./after"];
        args.extend_from_slice(extra);
        run(root, &args, true)
    };
    assert_eq!(compare(&["--diff-name-only", "true", "diff"]), "demo.js\n");
    assert_eq!(
        compare(&["diff", "--no-diff-name-only", "false"]),
        "demo.js\n"
    );
    // npm/cli 7acc3775 workspaces/libnpmdiff/lib/format-diff.js,
    // prefix fallbacks from "noPrefix" and "respect --tag-version-prefix option".
    assert_eq!(
        compare(&[
            "diff",
            "--diff-src-prefix=custom/",
            "--diff-src-prefix=",
            "--diff-dst-prefix=\u{feff} ",
            "--tag-version-prefix=",
        ]),
        compare(&["diff"])
    );
    let trimmed = compare(&["diff", "--diff-dst-prefix=  y/  "]);
    assert!(trimmed.contains("diff --git a/demo.js y/demo.js"));
    let patch = compare(&["--global", "false", "diff", "--diff-no-prefix=true"]);
    assert!(patch.contains("diff --git demo.js demo.js"));
    assert_eq!(
        compare(&["diff", "--diff-name-only=false", "--diff-no-prefix"]),
        patch
    );
}

#[test]
fn all_shorthand_does_not_enable_binary_patches() {
    let dir = versions();
    for version in ["2.0.0", "3.0.0"] {
        let file = dir.path().join(version).join("image.png");
        fs::write(file, format!("pixel-{version}\n")).unwrap();
    }
    let compare = |flag: &str| {
        run(
            dir.path(),
            &["diff", "--diff=./2.0.0", "--diff=./3.0.0", flag],
            true,
        )
    };
    let normal = compare("--no-diff-text");
    assert!(normal.contains("image.png"));
    assert!(!normal.contains("+pixel-3.0.0"));
    for flag in ["-a", "--a", "--all", "--all=false", "--no-all"] {
        assert_eq!(compare(flag), normal);
    }
    assert_eq!(compare("--diff-text"), normal);
}

#[test]
fn diff_usage_includes_the_reason_and_reference_for_json_requests() {
    let tmp = tempfile::tempdir().unwrap();
    for (options, reason) in [
        (
            &[][..],
            "Needs multiple arguments to compare or run from a project dir.",
        ),
        (
            &["--diff=1.0.0", "--diff=2.0.0"],
            "Needs to be run from a project dir in order to diff two versions.",
        ),
        (
            &["--diff=a", "--diff=b", "--diff=c"],
            "Can't use more than two --diff arguments.",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("npm_config_offline", "true")
            .arg("diff")
            .args(options)
            .args(["--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EUSAGE");
        assert_eq!(report["error"]["detail"], "");
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(
            summary.starts_with(&format!(
                "{reason}\n\nThe registry diff command\n\nUsage:\nmod diff "
            )),
            "{summary}"
        );
        assert!(summary.ends_with("Run \"mod help diff\" for more info"));
    }
}

// npm/cli 7acc3775 test/lib/commands/diff.js "too many args" reaches
// Diff.exec only after execCommandClass has checked the local owner.
#[test]
fn diff_checks_developer_engines_before_argument_count() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(tmp.path().join("package.json"), owner).unwrap();
    for (flag, expected) in [
        ("--no-force", "mod error code EBADDEVENGINES"),
        ("--force", "Can't use more than two --diff arguments."),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(["diff", "--diff=a", "--diff=b", "--diff=c"])
            .args(["--offline", flag])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "{err}");
    }
}
