//! npm/cli lib/commands/ls.js, ll.js and explain.js on a non-TTY.
use std::{fs, process::Command};

fn compare(settings: &str, args: &[&str]) -> String {
    compare_layout(settings, args, None)
}

fn compare_layout(settings: &str, args: &[&str], lock: Option<&str>) -> String {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("app");
    let src = root.join("src");
    let dep = root.join("node_modules/dep");
    let leaf = root.join("node_modules/leaf");
    for dir in [&src, &dep, &leaf] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"dep":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        dep.join("package.json"),
        r#"{"name":"dep","version":"1.0.0","dependencies":{"leaf":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        leaf.join("package.json"),
        r#"{"name":"leaf","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join(".npmrc"), settings).unwrap();
    if let Some(data) = lock {
        fs::write(root.join("package-lock.json"), data).unwrap();
    }
    let run = |mut command: Command| {
        let home = tempfile::tempdir().unwrap();
        command.current_dir(&src).env_clear();
        for key in [
            "PATH",
            "SystemRoot",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let result = command
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("npm_config_userconfig", home.path().join("user.npmrc"))
            .env("npm_config_globalconfig", home.path().join("global.npmrc"))
            .env("npm_config_update_notifier", "false")
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?} {result:?}");
        assert!(result.stderr.is_empty(), "{args:?} {result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm), "{args:?} settings {settings:?}");
    }
    if let Some(data) = lock {
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            data
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(leaf.join("package.json")).unwrap()).unwrap();
        assert_eq!(manifest["version"], "1.0.0");
    }
    actual
}

#[test]
fn parseable_depth_and_long_are_inherited_and_overridable() {
    let settings = "parseable=true\nlong=true\ndepth=1\n";
    let deep = compare(settings, &["list"]);
    assert_eq!(deep.lines().count(), 3);
    assert!(deep.lines().last().unwrap().ends_with(":leaf@1.0.0"));
    let shallow = compare(settings, &["ls", "--depth=0", "--no-long"]);
    assert_eq!(shallow.lines().count(), 2);
    assert!(!shallow.contains("@1.0.0"));
    let all = compare("all=true\nparseable=true\n", &["ls"]);
    assert_eq!(all.lines().count(), 3);
    let direct = compare("all=true\nparseable=true\n", &["ls", "--no-all"]);
    assert_eq!(direct.lines().count(), 2);
}

#[test]
fn long_list_aliases_force_long_even_after_explicit_negation() {
    for alias in ["ll", "la"] {
        let output = compare("long=false\n", &[alias, "--no-long", "--parseable"]);
        assert!(output.lines().last().unwrap().ends_with(":dep@1.0.0"));
    }
}

#[test]
fn piped_listing_and_explanation_distinguish_true_from_always() {
    let plain = compare(
        "color=always\nunicode=false\n",
        &["list", "--color", "true"],
    );
    assert!(!plain.contains('\x1b'));
    assert!(plain.contains("\x60-- dep@1.0.0"));
    let colored = compare("color=always\nunicode=true\n", &["ls"]);
    assert!(colored.contains("\x1b[0m└── dep@1.0.0"));
    let why = compare("color=always\n", &["why", "--color=true", "dep"]);
    assert!(!why.contains('\x1b'));
    assert!(why.contains("dep@1.0.0"));
}

#[test]
fn depth_compares_integer_tree_levels_against_a_number() {
    for (flag, lines) in [("--depth=-1", 1), ("--depth=0.5", 2), ("--depth=1e0", 3)] {
        let actual = compare("all=true\n", &["ls", "--parseable", flag]);
        assert_eq!(actual.lines().count(), lines, "{flag}: {actual}");
    }
    let inherited = compare("depth=-1\n", &["ls", "--parseable"]);
    assert_eq!(inherited.lines().count(), 1);
}

#[test]
fn parseable_long_splits_virtual_and_actual_trees_without_rewriting_either() {
    let lock = r#"{
        "name":"app","version":"1.0.0","lockfileVersion":3,
        "packages":{
            "":{"name":"app","version":"1.0.0","dependencies":{"dep":"^1.0.0"}},
            "node_modules/dep":{"version":"1.0.0","dependencies":{"leaf":"^1.0.0"}},
            "node_modules/leaf":{"version":"1.1.0"}
        }
    }"#;
    let settings = "package-lock-only=true\nparseable=true\nall=true\n";
    for (flags, version) in [
        (&["ll"][..], "1.1.0"),
        (&["ll", "--no-package-lock-only"][..], "1.0.0"),
        (
            &["ls", "--long", "--package-lock-only", "false"][..],
            "1.0.0",
        ),
        (
            &["ls", "--long", "--no-package-lock-only", "false"][..],
            "1.1.0",
        ),
    ] {
        let actual = compare_layout(settings, flags, Some(lock));
        assert_eq!(actual.lines().count(), 3);
        assert!(
            actual
                .lines()
                .last()
                .unwrap()
                .ends_with(&format!(":leaf@{version}")),
            "{actual}"
        );
    }
}

#[test]
fn project_json_and_explicit_negation_apply_to_list_and_why() {
    for base in [&["list"][..], &["why", "dep"][..]] {
        for (settings, extra, as_json) in [
            ("json=true\n", &[][..], true),
            ("json=true\n", &["--no-json"][..], false),
            ("json=true\n", &["--json", "false"][..], false),
            ("json=false\n", &["--no-json", "false"][..], true),
            ("json=true\n", &["--no-json", "--json"][..], true),
        ] {
            let mut args = base.to_vec();
            args.extend_from_slice(extra);
            let output = compare(&format!("unicode=false\n{settings}"), &args);
            if as_json {
                let doc: serde_json::Value = serde_json::from_str(&output).unwrap();
                if base[0] == "list" {
                    assert_eq!(doc["dependencies"]["dep"]["version"], "1.0.0");
                } else {
                    assert_eq!(doc[0]["location"], "node_modules/dep");
                }
            } else {
                assert!(output.contains("dep@1.0.0"), "{args:?} {output}");
                assert!(serde_json::from_str::<serde_json::Value>(&output).is_err());
            }
        }
    }
}

#[test]
fn depth_accepts_bare_numeric_and_nullable_values_and_validates_the_last_one() {
    for (settings, flags, lines) in [
        ("", &["--depth"][..], 3),
        ("", &["--depth=1", "--depth=null"][..], 2),
        ("", &["--depth=1", "--depth=bad"][..], 2),
        ("depth=1\n", &["--depth=bad"][..], 3),
        ("depth=1\n", &["--no-depth"][..], 2),
        ("", &["--no-depth=1"][..], 3),
        ("", &["--depth=Infinity"][..], 3),
        ("", &["--depth=-Infinity"][..], 1),
        ("", &["--all", "--depth=false"][..], 3),
    ] {
        let mut args = vec!["ls", "--silent", "--parseable"];
        args.extend_from_slice(flags);
        assert_eq!(compare(settings, &args).lines().count(), lines, "{args:?}");
    }
}

#[test]
fn direct_installed_git_shorthand_uses_agreeing_public_lock_for_display_only() {
    use serde_json::{Value, json};
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = project.path();
    let pkg = root.join("node_modules/ghshort");
    fs::create_dir_all(&pkg).unwrap();
    let pin = "a9ee72ebc8fe3975f1b0c7aeb3a8f2a806a432eb";
    let request = "github:isaacs/abbrev-js";
    let src = format!("{request}#{pin}");
    let expected = format!("git+ssh://git@github.com/isaacs/abbrev-js.git#{pin}");
    let root_json = json!({"name":"root","version":"1.0.0","dependencies":{"ghshort":request}});
    let leaf = json!({"name":"abbrev","version":"1.1.1","_from":request,"_resolved":src});
    fs::write(root.join("package.json"), root_json.to_string()).unwrap();
    fs::write(pkg.join("package.json"), leaf.to_string()).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", home.path())
            .env("npm_config_userconfig", home.path().join("user"))
            .env("npm_config_globalconfig", home.path().join("global"))
            .env("npm_config_registry", "http://127.0.0.1:9")
            .env("npm_config_update_notifier", "false")
            .args(args)
            .args(["--offline", "--json", "--loglevel=silent"])
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        )
    };
    let (code, unlocked) = run(&["ls", "--all"]);
    assert_eq!(code, 1);
    assert!(
        unlocked["dependencies"]["ghshort"]
            .get("resolved")
            .is_none()
    );
    assert!(unlocked["dependencies"]["ghshort"]["invalid"].is_string());
    let lock = json!({"name":"root","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{"ghshort":{"version":src,"from":request}}})
    .to_string();
    fs::write(root.join("package-lock.json"), &lock).unwrap();
    let (code, ls) = run(&["ls", "--all"]);
    assert_eq!(code, 0, "{ls}");
    assert!(ls.get("problems").is_none());
    assert_eq!(ls["dependencies"]["ghshort"]["resolved"], expected);
    let (code, query) = run(&["query", ".prod"]);
    assert_eq!(code, 0);
    let actual = query
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["location"] == "node_modules/ghshort")
        .unwrap();
    assert_eq!(actual["resolved"], expected);
    assert_eq!(run(&["query", "[resolved]"]), (0, json!([])));
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock
    );
    assert_eq!(
        fs::read_to_string(pkg.join("package.json")).unwrap(),
        leaf.to_string()
    );
}
