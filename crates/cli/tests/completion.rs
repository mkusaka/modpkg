//! Selected completion cases from npm/cli test/lib/commands/completion.js.
use std::{fs, process::Command};
#[test]
fn complete_without_executing_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"scripts":{"build":"exit 1","build:docs":"exit 1","bad;echo":"exit 2"}}"#,
    )
    .unwrap();
    let run = |words: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["completion", "--"])
            .args(words)
            .env("COMP_CWORD", (words.len() - 1).to_string())
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    for words in [
        &["mod", "run", "b"][..],
        &["mod", "--silent", "rum", "b"],
        &["mod", "--loglevel", "silent", "run-script", "b"],
        &["mod", "--offline", "false", "urn", "b"],
        &["mod", "--json", "true", "runScript", "b"],
        &["mod", "--No-no-offline", "false", "run", "b"],
        &["mod", "--color", "always", "rum", "b"],
        &["mod", "--no-browser", "run", "urn", "b"],
        &["mod", "-n", "null", "run-script", "b"],
        &["mod", "-m", "--offline", "false", "run", "b"],
        &["mod", "--call", "--json", "true", "rum", "b"],
    ] {
        assert_eq!(run(words), "build\nbuild:docs\n", "{words:?}");
    }
    assert!(run(&["mod", "inst"]).lines().any(|s| s == "install"));
    assert_eq!(run(&["mod", "pkg", "g"]), "get\n");
    assert_eq!(run(&["mod", "i", "--off"]), "--offline\n");
}

#[test]
fn install_completes_only_one_package_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("arborist")).unwrap();
    fs::write(root.join("arborist/package.json"), "{}").unwrap();
    fs::write(root.join("arborist.txt"), "just a file").unwrap();
    fs::create_dir(root.join("other-dir")).unwrap();
    fs::write(root.join("other-dir/a"), "a").unwrap();
    let complete = |word: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["completion", "--", "mod", "install", word])
            .env("COMP_CWORD", "2")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(complete("./ar"), "arborist\n");
    for word in [
        "/does/not/exist",
        "./pa",
        "./othe",
        "http://path/to/url",
        "toto",
        "/",
    ] {
        assert_eq!(complete(word), "", "{word}");
    }
    fs::create_dir(root.join("art")).unwrap();
    fs::write(root.join("art/package.json"), "{}").unwrap();
    assert_eq!(complete("./ar"), "");
}

// npm/cli 7acc3775 test/lib/commands/install.js "completion to folder - has a match".
// The provider receives partialWord even after earlier package operands.
#[test]
fn install_completes_a_folder_after_another_package() {
    let tmp = tempfile::tempdir().unwrap();
    let package = tmp.path().join("vendor/arborist");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("package.json"), "{}").unwrap();
    for args in [
        &["install", "foo"][..],
        &["--offline", "i", "foo", "bar"],
        &["install", "--tag", "latest", "foo"],
        &["install", "foo", "--"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["completion", "--", "mod"])
            .args(args)
            .arg("vendor/ar")
            .env("COMP_CWORD", (args.len() + 1).to_string())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        if args.last() == Some(&"--") {
            assert!(out.stdout.is_empty());
        } else {
            assert_eq!(out.stdout.as_slice(), b"vendor/arborist\n", "{args:?}");
        }
    }
}

#[test]
fn installed_names_with_explicit_global_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("global");
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    fs::create_dir_all(modules.join("@scope/tool")).unwrap();
    fs::create_dir_all(root.join("node_modules/project")).unwrap();
    let complete = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["completion", "--", "mod", "explore"])
            .args(args)
            .arg("")
            .env("COMP_CWORD", (2 + args.len()).to_string())
            .env("npm_config_prefix", &prefix)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(complete(&[]), "@scope/tool -g\nproject\n");
    assert_eq!(complete(&["--global"]), "@scope/tool\n");
    // npm/cli 7acc3775 test/lib/utils/installed-shallow.js, global set/unset.
    // nopt consumes a separate boolean before counting remaining operands.
    for flag in ["--global", "-g"] {
        assert_eq!(complete(&[flag, "false", "project"]), complete(&[]));
        assert_eq!(complete(&[flag, "true", "project"]), "@scope/tool\n");
    }
    assert_eq!(complete(&["--no-global", "false"]), "@scope/tool\n");
    assert_eq!(complete(&["--no-global=false"]), "@scope/tool\n");
    assert_eq!(complete(&["--no-global", "true"]), complete(&[]));
    assert_eq!(complete(&["project", "other"]), "");
}

// npm/cli 7acc3775 test/lib/commands/uninstall.js "completion" and
// test/lib/utils/installed-shallow.js "global not set, include globals with -g".
#[test]
fn uninstall_completion_uses_the_user_prefix_without_a_global_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    for name in ["foo", "bar"] {
        fs::create_dir_all(project.join("node_modules").join(name)).unwrap();
    }
    let prefix = tmp.path().join("global");
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    fs::create_dir_all(modules.join("@scope/y")).unwrap();
    fs::create_dir_all(modules.join("x")).unwrap();
    let user = tmp.path().join("user.npmrc");
    let path = prefix.to_string_lossy().replace('\\', "/");
    fs::write(&user, format!("prefix={path}\n")).unwrap();
    fs::write(project.join(".npmrc"), format!("prefix={path}/ignored\n")).unwrap();
    let complete = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&project)
            .args(["completion", "--", "mod"])
            .args(args)
            .arg("")
            .env("COMP_CWORD", (args.len() + 1).to_string())
            .env_remove("PREFIX")
            .env_remove("NPM_CONFIG_PREFIX")
            .env_remove("npm_config_prefix")
            .env_remove("NPM_CONFIG_USERCONFIG")
            .env("npm_config_userconfig", &user)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let combined = "@scope/y -g\nbar\nfoo\nx -g\n";
    assert_eq!(complete(&["uninstall"]), combined);
    // installed-shallow.js "global set, include globals and not locals".
    assert_eq!(complete(&["-g", "uninstall"]), "@scope/y\nx\n");
    assert_eq!(complete(&["--global", "true", "rm"]), "@scope/y\nx\n");
    assert_eq!(complete(&["-g", "rm", "--no-global"]), combined);
}

// npm/cli 7acc3775 test/lib/commands/update.js "completion" and
// test/lib/utils/installed-deep.js "limit depth" through the shell dispatcher.
#[test]
fn update_completion_respects_configured_depth_and_cli_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let foo = root.join("node_modules/foo");
    let bar = foo.join("node_modules/bar");
    fs::create_dir_all(&bar).unwrap();
    let packages = [
        (root, "project"),
        (foo.as_path(), "foo"),
        (bar.as_path(), "bar"),
    ];
    for (dir, name) in packages {
        let pkg = serde_json::json!({"name": name, "version": "1.0.0"});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    fs::write(root.join(".npmrc"), "depth=0\n").unwrap();
    let complete = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["completion", "--", "mod", "update"])
            .args(args)
            .arg("")
            .env("COMP_CWORD", (2 + args.len()).to_string())
            .env("npm_config_prefix", root.join("global"))
            .env_remove("npm_config_depth")
            .env_remove("NPM_CONFIG_DEPTH")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(complete(&[]), "foo\n");
    assert_eq!(complete(&["--depth=0.5"]), "foo\n");
    assert_eq!(complete(&["--depth", "1"]), "bar\nfoo\n");
}

#[test]
fn fish_run_uses_index_order_and_utf16_description_limits() {
    let root = tempfile::tempdir().unwrap();
    let scripts = serde_json::json!({
        "scripts": {
            "12": "touch unexpected",
            "1": format!("{}\u{1f680}tail", "x".repeat(29)),
            "10": format!("{}\u{1f680}tail", "y".repeat(28)),
            "1bad;echo": "unsafe"
        }
    });
    fs::write(root.path().join("package.json"), scripts.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env("COMP_CWORD", "2")
        .env("COMP_LINE", "mod run 1")
        .env("COMP_POINT", "9")
        .env("COMP_FISH", "true")
        .args(["completion", "--", "mod", "run", "1"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!(
            "1\t{}\u{fffd}\n10\t{}\u{1f680}\n12\ttouch unexpected\n",
            "x".repeat(29),
            "y".repeat(28)
        )
    );
    assert!(!root.path().join("unexpected").exists());
}

#[test]
fn run_completion_cursor_counts_utf16_units_in_preceding_arguments() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"scripts":{"build":"exit 7","beta":"exit 8","test":"exit 9"}}"#,
    )
    .unwrap();
    let line = "npm -m \u{1f680} run build";
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env("COMP_CWORD", "4")
        .env("COMP_LINE", line)
        .env("COMP_POINT", (line.encode_utf16().count() - 4).to_string())
        .env("COMP_FISH", "false")
        .args(["completion", "--"])
        .args(line.split(' '))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"build\nbeta\n");
}

#[test]
fn config_completes_additional_get_and_delete_keys_in_definition_order() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(".npmrc");
    fs::write(&file, "tag=custom\n").unwrap();
    let expected = concat!(
        "allow-same-version\nallow-directory\nallow-file\nallow-git\nallow-remote\n",
        "allow-scripts\nallow-unused-patches\nallow-scripts-pending\nallow-scripts-pin\n"
    );
    for (line, output) in [
        ("npm get tag allow-", expected),
        ("npm --silent config get tag allow-", expected),
        ("npm config delete tag allow-", expected),
        ("npm config rm tag allow-", expected),
        ("npm config set tag allow-", ""),
        ("npm set tag allow-", ""),
    ] {
        let words: Vec<_> = line.split(' ').collect();
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .env("COMP_CWORD", (words.len() - 1).to_string())
            .env("COMP_LINE", line)
            .env("COMP_POINT", line.len().to_string())
            .args(["completion", "--"])
            .args(words)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(String::from_utf8(result.stdout).unwrap(), output, "{line}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "tag=custom\n");
    }
}

// npm/cli 7acc3775 install.js "completion to folder - has a match",
// through completion.js wrap and its option terminator handling.
#[test]
fn shell_filters_install_folders_after_path_normalization() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("vendor/arborist");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("package.json"), "{}").unwrap();
    for (line, expected) in [
        ("mod install foo vendor/ar", "vendor/arborist\n"),
        ("mod install foo -- vendor/ar", "vendor/arborist\n"),
        ("mod i -- --offline vendor/ar", "vendor/arborist\n"),
        ("mod install ./vendor/ar", ""),
        ("mod install -- ./vendor/ar", ""),
        ("mod run -- install vendor/ar", ""),
    ] {
        let words: Vec<_> = line.split_whitespace().collect();
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["completion", "--"])
            .args(&words)
            .env("COMP_LINE", line)
            .env("COMP_POINT", line.len().to_string())
            .env("COMP_CWORD", (words.len() - 1).to_string())
            .output()
            .unwrap();
        assert!(output.status.success(), "{line}: {output:?}");
        assert_eq!(output.stdout, expected.as_bytes(), "{line}");
    }
}
