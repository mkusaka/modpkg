//! Local terminal help scenarios from npm/cli test/lib/commands/help.js.
use std::process::Command;

fn invoke(args: &[&str], ok: bool) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn list_commands() {
    let out = invoke(&["--help"], true);
    assert!(out.contains("mod install"));
    assert!(out.contains("mod ci"));
    assert!(out.contains("Compatibility is partial"));
    assert_eq!(invoke(&["help"], true), out);
}
#[test]
fn single_topic_and_alias() {
    let out = invoke(&["help", "run"], true);
    assert!(out.contains("--workspace"));
    assert_eq!(invoke(&["help", "run-script"], true), out);
    assert_eq!(
        invoke(&["run", "--help"], true),
        invoke(&["run", "--usage"], true)
    );
    let exec = invoke(&["help", "exec"], true);
    assert!(exec.contains("Use -- before the command to pass flags through"));
    assert!(exec.contains("With --yes, missing registry packages are installed in the exec cache"));
    assert_eq!(
        invoke(&["help", "unknown"], true).trim(),
        "No matches in help for: unknown"
    );
}

#[test]
fn search_multiple_terms_long_output_and_misses() {
    let text = invoke(&["help-search", "DEPENdencies", "offline"], true);
    assert!(text.starts_with("Top hits for \"DEPENdencies\" \"offline\""));
    let first = text.lines().nth(2).unwrap();
    assert!(first.contains("DEPENdencies:") && first.contains("offline:"));
    assert!(text.lines().filter(|s| s.starts_with("mod help ")).count() <= 10);
    invoke(&["help-search", "--long", "--sbom-format"], false);
    let text = invoke(&["help-search", "--long", "--", "--sbom-format"], true);
    assert!(text.contains("mod help sbom"));
    assert!(text.contains("software bill of materials"));
    assert_eq!(
        invoke(&["help-search", "zzz_not_found"], true).trim(),
        "No matches in help for: zzz_not_found"
    );
    invoke(&["help-search"], false);
}

#[test]
fn startup_shortcuts_preserve_aliases_and_exact_output() {
    let help = invoke(&[], false);
    for flag in ["-h", "--help", "help"] {
        assert_eq!(invoke(&[flag], true), help);
    }
    assert!(!help.lines().any(|line| line.ends_with(' ')));
    let version = format!("{}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["-v", "--version"] {
        assert_eq!(invoke(&[flag], true), version);
    }
    assert_eq!(
        invoke(&["help", "installTest"], true),
        invoke(&["help", "install-test"], true)
    );
    assert_eq!(
        invoke(&["i", "--help"], true),
        invoke(&["install", "--help"], true)
    );
}
#[test]
fn multiple_args_use_help_search() {
    assert_eq!(
        invoke(&["help", "run", "script"], true),
        invoke(&["help-search", "run", "script"], true)
    );
}
#[test]
fn missing_topic_uses_help_search() {
    assert_eq!(
        invoke(&["help", "asdfasdf"], true).trim(),
        "No matches in help for: asdfasdf"
    );
}
#[test]
fn sections_and_wildcards() {
    assert_eq!(
        invoke(&["help", "1", "un*"], true),
        invoke(&["help", "undeprecate"], true)
    );
    assert_eq!(
        invoke(&["help", "1", "i"], true),
        invoke(&["help", "install"], true)
    );
}

#[test]
fn help_completion_takes_one_topic() {
    for (index, line, words) in [
        ("2", "mod help ", vec!["mod", "help", ""]),
        ("2", "mod hlep ", vec!["mod", "hlep", ""]),
        (
            "4",
            "mod --viewer man hlep ",
            vec!["mod", "--viewer", "man", "hlep", ""],
        ),
        ("3", "mod help whoami ", vec!["mod", "help", "whoami", ""]),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .env("COMP_CWORD", index)
            .env("COMP_LINE", line)
            .env("COMP_POINT", line.len().to_string())
            .args(["completion", "--"])
            .args(words)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        if matches!(index, "2" | "4") {
            assert_eq!(text.lines().next(), Some("help"));
            assert!(text.lines().any(|line| line == "whoami"));
            for name in ["npmrc", "package-json", "package-lock-json"] {
                assert_eq!(text.lines().filter(|line| *line == name).count(), 1);
            }
            assert_eq!(text.lines().filter(|line| *line == "install").count(), 1);
        } else {
            assert!(text.is_empty())
        }
    }
}

#[test]
fn usage_modes() {
    let short = invoke(&["help", "--viewer=man", "--no-long"], true);
    assert!(short.contains("access,") && short.contains("approve-scripts,"));
    assert!(!short.contains("(in a browser)"));
    let browser = invoke(&["help", "--viewer", "browser"], true);
    assert!(browser.contains("mod help <command> (in a browser)"));
    let long = invoke(&["-l"], true);
    assert!(long.contains("Install project dependencies or add packages."));
    assert_eq!(long, invoke(&["--long"], true));
    assert_eq!(long, invoke(&["help", "--long"], true));
}

#[test]
fn usage_shorthands_select_the_command_reference() {
    let expected = invoke(&["ls", "--usage"], true);
    assert!(expected.contains("List installed packages"));
    for flag in ["-h", "-H", "-?", "--help", "--help=true", "-h=true"] {
        assert_eq!(invoke(&["ls", flag], true), expected);
        assert_eq!(invoke(&[flag, "list"], true), expected);
    }
    assert!(expected.ends_with("Run \"mod help ls\" for more info\n"));
    assert_eq!(expected.matches("\nUsage:").count(), 1);
    assert_eq!(invoke(&["--help", "true", "list"], true), expected);
    assert_eq!(invoke(&["--help", "true"], true), invoke(&["help"], true));
    for command in ["trust", "stage"] {
        let usage = invoke(&[command, "list", "--usage"], true);
        assert_eq!(invoke(&["-H", command, "list"], true), usage);
        assert_eq!(invoke(&[command, "list", "-?"], true), usage);
    }
}

#[test]
fn leading_option_values_do_not_hide_the_command_reference() {
    for (command, args) in [
        ("ls", &["--usage", "true", "list"][..]),
        ("ls", &["--json", "false", "--usage", "list"]),
        ("ls", &["--viewer", "man", "--usage", "list"]),
        ("install", &["--install-strategy", "nested", "--usage", "i"]),
        ("ci", &["--viewer", "man", "install-cl", "-H"]),
        ("run", &["-?", "true", "rum", "--", "--no-usage"]),
    ] {
        let expected = invoke(&[command, "--usage"], true);
        assert_eq!(invoke(args, true), expected, "{args:?}");
    }
}

#[test]
fn viewer_and_long_flags_are_not_topics() {
    assert_eq!(
        invoke(&["--viewer", "browser", "hlep"], true),
        invoke(&["help", "--viewer=browser"], true)
    );
    let topic = invoke(&["help", "1", "install"], true);
    assert_eq!(invoke(&["help", "--long", "1", "i"], true), topic);
    assert_eq!(invoke(&["--long", "false", "help", "i"], true), topic);
    assert_eq!(invoke(&["help", "i", "--no-long"], true), topic);
    assert_eq!(
        invoke(&["help", "run", "--long", "script"], true),
        invoke(&["help-search", "--long", "run", "script"], true)
    );
    assert_eq!(
        invoke(&["help", "--long", "false", "run", "script"], true),
        invoke(&["help-search", "run", "script"], true)
    );
}

#[cfg(unix)]
fn install_manual_fixture(root: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::fs;
    let bin = root.join("bin");
    let man = root.join("share/mod/man/man1");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&man).unwrap();
    let executable = bin.join("mod");
    let source = env!("CARGO_BIN_EXE_mod");
    if fs::hard_link(source, &executable).is_err() {
        fs::copy(source, &executable).unwrap();
    }
    (bin, man)
}

#[cfg(unix)]
#[test]
fn installed_woman_receives_one_quoted_manual_filename() {
    use std::{fs, os::unix::fs::PermissionsExt};

    // npm/cli test/lib/commands/help.js:156, with a Lisp string literal
    // instead of single quotes. Only the recording fixture is on PATH.
    let tmp = tempfile::tempdir().unwrap();
    let tmp_root = tmp.path().canonicalize().unwrap();
    let root = tmp_root.join("O'Reilly \"docs\" (1)");
    let (bin, man) = install_manual_fixture(&root);
    let executable = bin.join("mod");
    let page = man.join("npm-unpublish.1");
    fs::write(&page, "fixture").unwrap();
    fs::write(man.join("npm-uninstall.1"), "other").unwrap();
    let viewer = bin.join("emacsclient");
    fs::write(
        &viewer,
        "#!/bin/sh\n[ \"$#\" -eq 2 ] || exit 3\nprintf '%s\\n' \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&viewer, fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(executable)
        .current_dir(&root)
        .env("PATH", &bin)
        .env("HOME", &root)
        .args(["--viewer", "woman", "help", "--long", "?(un)publish"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let literal = serde_json::to_string(&page).unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("-e\n(woman-find-file {literal})\n")
    );
}

#[test]
fn section_five_file_topics_work_without_installed_manuals() {
    for (filename, title, example) in [
        ("package.json", "package.json(5)", "mod pkg get"),
        ("package-lock.json", "package-lock.json(5)", "mod ci"),
        ("npmrc", "npmrc(5)", "mod config get"),
    ] {
        let text = invoke(&["help", filename], true);
        assert!(text.starts_with(title), "{text}");
        assert!(text.contains(example), "{text}");
        let key = filename.replace(".json", "-json");
        assert_eq!(invoke(&["help", "5", &key], true), text);
        assert_eq!(invoke(&["help", "5", filename], true), text);
        assert!(!invoke(&["help", "1", filename], true).starts_with(title));
    }
    assert_eq!(
        invoke(&["help", "5", "package-lock*"], true),
        invoke(&["help", "package-lock.json"], true)
    );
}

#[test]
fn each_grouped_usage_names_the_action_and_accepts_leading_help() {
    for (group, actions) in [
        (
            "stage",
            &["publish", "list", "view", "approve", "reject", "download"][..],
        ),
        (
            "trust",
            &["github", "gitlab", "circleci", "list", "revoke"][..],
        ),
    ] {
        for &action in actions {
            let expected = invoke(&[group, action, "--usage"], true);
            assert!(
                expected.contains(&format!("mod {group} {action} ")),
                "{expected}"
            );
            assert_eq!(invoke(&["--help", group, action], true), expected);
        }
    }
}

#[cfg(unix)]
#[test]
fn installed_help_reports_spawn_errors_and_viewer_exit_codes() {
    use std::{fs, os::unix::fs::PermissionsExt};

    // npm/cli test/lib/commands/help.js:213,221, using a real child.
    let tmp = tempfile::tempdir().unwrap();
    // Pass the same absolute spelling to the executable and the viewer.
    // macOS may expose the temporary directory through /var -> /private/var.
    let canonical = tmp.path().canonicalize().unwrap();
    let root = canonical.as_path();
    let (bin, man) = install_manual_fixture(root);
    let executable = bin.join("mod");
    fs::write(man.join("npm-whoami.1"), "fixture").unwrap();
    let viewer = bin.join("man");
    let check = |message: &str| {
        let out = Command::new(&executable)
            .current_dir(root)
            .env("PATH", &bin)
            .env("HOME", root)
            .args(["help", "--viewer=man", "--silent", "--json", "whoami"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["error"]["summary"], message);
        assert!(value["error"].get("code").is_none());
        if message == "command failed" {
            let page = man.join("npm-whoami.1").canonicalize().unwrap();
            let detail = format!("SIGTERM\nman {}", page.display());
            assert_eq!(value["error"]["detail"], detail);
        } else {
            assert_eq!(value["error"]["detail"], "");
        }
    };
    check("help process exited with code: ENOENT");
    fs::write(&viewer, "#!/bin/sh\nexit 7\n").unwrap();
    fs::set_permissions(&viewer, fs::Permissions::from_mode(0o644)).unwrap();
    check("help process exited with code: EACCES");
    fs::set_permissions(&viewer, fs::Permissions::from_mode(0o755)).unwrap();
    check("help process exited with code: 7");
    fs::write(&viewer, "#!/bin/sh\nkill -TERM $$\n").unwrap();
    check("command failed");
}

#[test]
fn help_consumes_options_once_before_falling_back_to_search() {
    let usage = invoke(&["help"], true);
    for flags in [
        &["help", "--offline", "false"][..],
        &["help", "--unknown-cli-demo=opaque"],
        &["help", "--loglevel", "silent"],
    ] {
        assert_eq!(invoke(flags, true), usage);
    }
    let out = invoke(
        &[
            "help",
            "--silent",
            "--json",
            "--unknown-cli-demo=opaque",
            "absent-topic",
        ],
        false,
    );
    assert!(out.contains("EUNKNOWNCONFIG") && !out.contains("opaque"));
    assert_eq!(
        invoke(&["help", "--", "--offline"], true),
        invoke(&["help-search", "--", "--offline"], true)
    );
}

#[test]
fn leading_help_flags_preserve_the_search_topic() {
    let expected = invoke(&["help-search", "offline"], true);
    for flag in ["--long", "--color", "--json", "--offline"] {
        assert_eq!(
            invoke(&[flag, "false", "help-search", "offline"], true),
            expected
        );
    }
}
