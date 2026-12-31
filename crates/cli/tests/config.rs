//! Port of npm/cli test/lib/commands/config.js using isolated home and prefix paths.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(root: &Path, args: &[&str]) -> Output {
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(project)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("DEMO_SECRET", "sensitive-value")
        .arg("config")
        .args(args)
        .output()
        .unwrap()
}
fn ok(root: &Path, args: &[&str]) -> String {
    let out = invoke(root, args);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn config_usage_errors_render_the_requested_command_reference() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["config"][..],
        &["c", "unknown"],
        &["config", "set"],
        &["config", "delete"],
        &["config", "del"],
        &["config", "rm"],
        &["set"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(args)
            .args(["--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &result["error"];
        assert_eq!(error["code"], "EUSAGE");
        assert_eq!(error["detail"], "");
        let summary = error["summary"].as_str().unwrap();
        let cmd = if args[0] == "set" { "set" } else { "config" };
        assert!(
            summary.contains(&format!("\n\nUsage:\nmod {cmd} ")),
            "{summary}"
        );
        assert!(summary.ends_with(&format!("Run \"mod help {cmd}\" for more info")));
        assert!(!tmp.path().join(".npmrc").exists());
    }
}

#[test]
fn set_and_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let user = d.join(".npmrc");
    fs::write(
        &user,
        "; comment\r\naudit=false\r\n//example.invalid/:_authToken=${DEMO_SECRET}\r\n",
    )
    .unwrap();
    ok(d, &["set", "access", "restricted", "all=false", "audit"]);
    assert_eq!(
        ok(d, &["get", "access", "all"]),
        "access=restricted\nall=false\n"
    );
    let contents = fs::read_to_string(&user).unwrap();
    assert!(contents.starts_with("; comment\r\n//example.invalid/:_authToken=${DEMO_SECRET}\r\n"));
    assert!(!contents.contains("audit="));
    ok(
        d,
        &[
            "set",
            "@example:registry=https://registry.example/",
            "save-prefix=~",
        ],
    );
    assert_eq!(
        ok(d, &["get", "@example:registry"]),
        "https://registry.example/\n"
    );
    ok(d, &["delete", "access", "all"]);
    ok(d, &["rm", "save-prefix"]);
    assert_eq!(ok(d, &["get", "save-prefix"]), "^\n");
    let before = fs::read(&user).unwrap();
    for args in [
        &["delete"][..],
        &["set"],
        &["set", "tag=abc", "bad-option=true"],
        &["set", "tag=one\ntwo"],
        &["set", "production=true"],
        &["set", "_authToken=bad"],
    ] {
        assert!(!invoke(d, args).status.success());
        assert_eq!(fs::read(&user).unwrap(), before);
    }
}
#[test]
fn protected_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    ok(
        d,
        &["set", "//example.invalid/:_authToken", "sensitive-value"],
    );
    let user = d.join(".npmrc");
    assert!(
        fs::read_to_string(&user)
            .unwrap()
            .contains("//example.invalid/:_authToken=sensitive-value")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&user).unwrap().permissions().mode() & 0o077, 0);
    }
    fs::write(d.join("project/.npmrc"),"offline=true\nproxy=https://user:sensitive-value@proxy.example/\nemail=sensitive-value\ntag=${DEMO_SECRET}\n").unwrap();
    for args in [
        &["list"][..],
        &["ls", "--long"],
        &["get"],
        &["list", "--json"],
    ] {
        let out = ok(d, args);
        assert!(!out.contains("sensitive-value"));
    }
    for key in ["//example.invalid/:_authToken", "email", "proxy", "tag"] {
        let out = invoke(d, &["get", "offline", key]);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("sensitive-value"));
    }
    let public: Value = serde_json::from_str(&ok(d, &["list", "--json"])).unwrap();
    assert_eq!(public["offline"], true);
    assert!(public.get("proxy").is_none());
    ok(d, &["delete", "//example.invalid/:_authToken"]);
    assert_eq!(
        fs::metadata(&user).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}
#[test]
fn save_location_and_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    ok(d, &["set", "tag=global", "--global"]);
    ok(d, &["set", "tag=user"]);
    ok(d, &["set", "tag=project", "--location=project"]);
    assert_eq!(ok(d, &["get", "tag"]), "project\n");
    ok(d, &["del", "tag", "--location=project"]);
    assert_eq!(ok(d, &["get", "tag"]), "user\n");
    ok(d, &["delete", "tag"]);
    assert_eq!(ok(d, &["get", "tag"]), "global\n");
    ok(d, &["delete", "tag", "--location=global"]);
    assert_eq!(
        fs::metadata(d.join("etc/npmrc")).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}
#[test]
fn project_cannot_redirect_user_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::create_dir(d.join("project")).unwrap();
    fs::write(
        d.join("project/.npmrc"),
        "userconfig=../untouched\nlocation=global\n",
    )
    .unwrap();
    fs::write(d.join("untouched"), "untouched").unwrap();
    ok(d, &["set", "tag=test"]);
    assert_eq!(fs::read_to_string(d.join(".npmrc")).unwrap(), "tag=test\n");
    assert_eq!(
        fs::read_to_string(d.join("untouched")).unwrap(),
        "untouched"
    );
}

#[test]
fn npm_definition_defaults_and_list_types() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    assert_eq!(
        ok(
            d,
            &[
                "get",
                "tag",
                "save-prefix",
                "fetch-timeout",
                "fetch-retry-factor",
                "audit",
                "audit-level",
                "allow-remote",
                "install-strategy",
                "fund",
                "cache-max",
                "workspace",
                "unknown"
            ]
        ),
        "tag=latest\nsave-prefix=^\nfetch-timeout=300000\nfetch-retry-factor=10\naudit=true\naudit-level=null\nallow-remote=none\ninstall-strategy=hoisted\nfund=true\ncache-max=Infinity\nworkspace=\nunknown=undefined\n"
    );
    let list: Value = serde_json::from_str(&ok(d, &["ls", "--json"])).unwrap();
    assert_eq!(list["fetch-retry-mintimeout"], 10_000);
    let version = ok(d, &["get", "npm-version"]);
    assert_eq!(version.trim(), "12.2.3");
    assert_eq!(list["npm-version"], version.trim());
    assert_eq!(list["json"], true);
    assert_eq!(list["strict-ssl"], true);
    assert_eq!(list["workspace"], serde_json::json!([]));
    assert_eq!(list["cache-max"], Value::Null);
    assert_eq!(
        list["global-ignore-file"],
        d.join("etc").join("npmignore").display().to_string()
    );
    assert!(list.get("_auth").is_none());
    assert_eq!(list["provenance"], false);
    assert_eq!(list["provenance-file"], Value::Null);
    assert_eq!(list["location"], "user");
    for key in [
        "_auth",
        "otp",
        "password",
        "username",
        "//reg.invalid/:_authToken",
    ] {
        let out = invoke(d, &["get", "tag", key]);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn location_layers_and_redacted_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    ok(d, &["set", "tag=from-global", "--location", "global"]);
    ok(d, &["set", "tag=from-user", "--location=user"]);
    ok(d, &["set", "tag=from-project", "--location=project"]);
    fs::write(
        d.join(".npmrc"),
        "tag=from-user\nproxy=https://private:unprintable@example.invalid/\n",
    )
    .unwrap();
    fs::write(d.join("project/.npmrc"), "tag=from-project\nproxy=false\n").unwrap();
    let long = ok(d, &["ls", "-l"]);
    assert!(long.contains("; \"default\" config from default values"));
    assert!(long.contains("; tag = \"latest\" ; overridden by project"));
    assert!(long.contains("; tag = \"from-global\" ; overridden by project"));
    assert!(long.contains("; tag = \"from-user\" ; overridden by project"));
    assert!(long.contains("\ntag = \"from-project\""));
    assert!(long.contains("proxy = (protected) ; overridden by project"));
    assert!(!long.contains("unprintable"));
    assert_eq!(ok(d, &["get", "tag", "--location=global"]), "from-user\n");
    assert_eq!(ok(d, &["get", "tag", "--location=user"]), "from-project\n");
    let list: Value = serde_json::from_str(&ok(d, &["list", "--json"])).unwrap();
    assert_eq!(list["proxy"], false);
    let warning = "mod warn invalid config location=\"bad\" set in command line options\n\
                   mod warn invalid config Must be one of: global, user, project\n";
    let invalid = invoke(d, &["get", "tag", "--location", "bad"]);
    assert!(invalid.status.success(), "{invalid:?}");
    assert_eq!(invalid.stdout, b"from-project\n");
    assert_eq!(invalid.stderr, warning.as_bytes());

    // With a configured selector npm rejects local config commands before
    // rendering a list. The project layer still contains its original array.
    fs::write(
        d.join("project/.npmrc"),
        "tag=from-project\nproxy=false\nworkspace[]=pkg\n",
    )
    .unwrap();
    let env = ["HOME", "PREFIX", "USERPROFILE"]
        .map(|key| (key.to_owned(), d.to_string_lossy().into_owned()))
        .into_iter()
        .collect();
    let cfg = modpkg_config::Config::load_from(&d.join("project"), &env, &Default::default(), None)
        .unwrap();
    let layers = cfg.display_layers();
    let list = &layers[&modpkg_config::Source::Project];
    assert_eq!(list["workspace"], serde_json::json!(["pkg"]));
    assert_eq!(list["proxy"], false);
    assert_eq!(ok(d, &["get", "tag", "--location=global"]), "from-user\n");
    for args in [
        &["ls", "-l"][..],
        &["get", "tag", "--location=user"],
        &["list", "--json"],
        &["get", "tag", "--location", "bad"],
    ] {
        let mut args = args.to_vec();
        args.push("--logs-max=0");
        let out = invoke(d, &args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let prefix = if args.contains(&"bad") { warning } else { "" };
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "{prefix}mod error code ENOWORKSPACES\n\
             mod error This command does not support workspaces.\n\
             mod error Log files were not written due to the config logs-max=0\n"
            )
        );
        if args.contains(&"--json") {
            assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap(),
                serde_json::json!({"error":{"code":"ENOWORKSPACES","summary":"This command does not support workspaces.","detail":""}})
            );
        } else {
            assert!(out.stdout.is_empty());
        }
    }
}

#[test]
fn suppress_interpolated_cli_and_derived_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for mode in ["--long", "--json"] {
        let result = ok(
            d,
            &[
                "ls",
                mode,
                "--tag=${DEMO_SECRET}",
                "--prefix=${DEMO_SECRET}",
            ],
        );
        assert!(!result.contains("sensitive-value"));
    }
    for key in ["tag", "prefix", "globalconfig", "global-ignore-file"] {
        let output = invoke(
            d,
            &[
                "get",
                key,
                "--tag=${DEMO_SECRET}",
                "--prefix=${DEMO_SECRET}",
            ],
        );
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("sensitive-value"));
    }
}

#[test]
fn redacted_proxy_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let plain = "https://proxy.example.invalid/";
    ok(root, &["set", "proxy", plain]);
    assert_eq!(ok(root, &["get", "proxy"]).trim(), plain);
    let proxy = "https://u:fixture-password@proxy.example.invalid/";
    ok(root, &["set", "proxy", proxy]);
    let out = invoke(root, &["get", "proxy"]);
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("proxy option is protected"));
    let list = ok(root, &["ls"]);
    assert!(list.contains(r#"proxy = "https://u:***@proxy.example.invalid/""#));
    let json = ok(root, &["ls", "--json"]);
    for text in [list, error, json] {
        assert!(!text.contains("fixture-password"));
    }
}

fn repair_fixture(user_only: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let user = root.join(".npmrc");
    let global = root.join("etc/npmrc");
    fs::create_dir_all(global.parent().unwrap()).unwrap();
    let original = "_authtoken=notatoken\n_authToken=afaketoken";
    fs::write(&global, original).unwrap();
    fs::write(&user, "_authtoken=thisisinvalid\n_auth=beef").unwrap();
    let mut args = vec!["fix"];
    if user_only {
        args.push("--location=user");
    }
    let output = ok(root, &args);
    assert!(!output.contains("afaketoken") && !output.contains("beef"));
    assert!(output.contains("`_authtoken` deleted from user config"));
    assert!(output.contains("`_auth` renamed to `//registry.npmjs.org/:_auth` in user config"));
    assert_eq!(
        fs::read_to_string(user).unwrap(),
        "//registry.npmjs.org/:_auth=beef\n"
    );
    let saved = fs::read_to_string(global).unwrap();
    if user_only {
        assert!(!output.contains("global config"));
        assert_eq!(saved, original);
    } else {
        assert!(output.contains("`_authtoken` deleted from global config"));
        assert!(output.contains("`_authToken` renamed to `//registry.npmjs.org/:_authToken`"));
        assert_eq!(saved, "//registry.npmjs.org/:_authToken=afaketoken\n");
    }
}

#[test]
fn repair_all_configs() {
    repair_fixture(false);
}

#[test]
fn repair_selected_location() {
    repair_fixture(true);
}

#[test]
fn repair_rejects_project_registry() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let user = root.join(".npmrc");
    let original = "_authToken=afaketoken";
    fs::write(&user, original).unwrap();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(
        root.join("project/.npmrc"),
        "registry=https://example.invalid/",
    )
    .unwrap();
    let output = invoke(root, &["fix"]);
    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(user).unwrap(), original);
}

#[test]
fn json_operands_are_bound_once_in_original_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for args in [
        ["get", "json", "--json", "--no-json"],
        ["get", "json", "--json", "false"],
        ["--json", "false", "get", "json"],
    ] {
        assert_eq!(ok(root, &args), "false\n");
    }
    assert_eq!(ok(root, &["get", "json", "--no-json", "--json"]), "true\n");
}

#[test]
fn logging_shorthands_are_options_on_either_side_of_get() {
    let root = tempfile::tempdir().unwrap();
    for (flag, level) in [
        ("-d", "info"),
        ("-q", "warn"),
        ("--quiet", "warn"),
        ("-s", "silent"),
        ("--silent", "silent"),
        ("--verbose", "verbose"),
        ("--dd", "verbose"),
        ("--ddd", "silly"),
    ] {
        for args in [[flag, "get", "loglevel"], ["get", "loglevel", flag]] {
            assert_eq!(ok(root.path(), &args), format!("{level}\n"), "{args:?}");
        }
    }
}

#[test]
fn global_and_project_switches_bind_before_the_action() {
    let dir = tempfile::tempdir().unwrap();
    for (flag, value, key, expected) in [
        ("--global", "false", "global", "false"),
        ("--no-global", "false", "global", "true"),
        ("--local", "true", "global", "false"),
        ("--local", "false", "global", "true"),
        ("--long", "false", "long", "false"),
        ("--no-fund", "false", "fund", "true"),
        ("--offline", "true", "offline", "true"),
    ] {
        for args in [[flag, value, "get", key], ["get", key, flag, value]] {
            assert_eq!(ok(dir.path(), &args), format!("{expected}\n"), "{args:?}");
        }
    }
}

#[test]
fn explicit_scope_on_config_writes_updates_only_the_selected_layer() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    ok(d, &["set", "--global", "true", "tag=global"]);
    ok(d, &["set", "tag=user", "--global", "false"]);
    ok(d, &["set", "tag=project", "--local", "-L", "project"]);
    let read = |path: &str| fs::read_to_string(d.join(path)).unwrap();
    assert_eq!(read("project/.npmrc").trim(), "tag=project");
    assert_eq!(read(".npmrc").trim(), "tag=user");
    assert_eq!(read("etc/npmrc").trim(), "tag=global");
    ok(d, &["delete", "tag", "--no-global", "false"]);
    assert!(!d.join("etc/npmrc").exists());
    assert_eq!(read(".npmrc").trim(), "tag=user");
    assert_eq!(read("project/.npmrc").trim(), "tag=project");
}

#[test]
fn query_boolean_definitions_and_negations() {
    let tmp = tempfile::tempdir().unwrap();
    for key in [
        "engine-strict",
        "strict-peer-deps",
        "legacy-peer-deps",
        "install-links",
        "save-peer",
        "ignore-patch-failures",
        "provenance",
        "include-attestations",
    ] {
        let flag = format!("--no-{key}");
        let positive = ok(tmp.path(), &["get", key, &flag, "false"]);
        let negative = ok(tmp.path(), &["get", key, &flag, "true"]);
        assert_eq!(positive.trim(), "true", "{key}");
        assert_eq!(negative.trim(), "false", "{key}");
    }
}

#[test]
fn query_uses_leading_options_without_dispatching_their_values() {
    let tmp = tempfile::tempdir().unwrap();
    for (options, key, expected) in [
        (["-m", "run"], "message", "run"),
        (["-c", "test"], "call", "test"),
        (["--color", "always"], "color", "always"),
        (
            ["--include-attestations", "false"],
            "include-attestations",
            "false",
        ),
        (["--no-strict-ssl", "false"], "strict-ssl", "true"),
        (["-n", "false"], "yes", "true"),
        (["--no-browser", "run"], "browser", "true"),
        (["-l", "false"], "long", "false"),
        (["--No-engine-strict", "true"], "engine-strict", "false"),
        (["--expect-results", "null"], "expect-results", "null"),
        (["-n", "null"], "yes", "null"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args(options)
            .args(["c", "get", key])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), expected);
    }
}

#[test]
fn query_mixed_booleans_follow_nopt_lookahead() {
    let tmp = tempfile::tempdir().unwrap();
    for (key, flag, value, expected) in [
        ("browser", "--browser", "firefox", "true"),
        ("browser", "--no-browser", "run", "true"),
        ("browser", "--no-browser", "--which=2", "true"),
        ("browser", "--browser", "0", "false"),
        ("browser", "--no-browser", "null", "null"),
        ("color", "--no-color", "always", "always"),
        ("expect-results", "--expect-results", "null", "null"),
        ("yes", "--no-yes", "null", "null"),
        ("engine-strict", "--No-engine-strict", "true", "false"),
        ("install-links", "--NO-no-NO-install-links", "false", "true"),
    ] {
        let result = ok(tmp.path(), &["get", key, flag, value]);
        assert_eq!(result.trim(), expected, "{flag} {value}");
    }
}

#[test]
fn query_keeps_non_boolean_inline_operands_as_keys() {
    let tmp = tempfile::tempdir().unwrap();
    for (key, flag, enabled) in [
        ("strict-ssl", "--strict-ssl", true),
        ("engine-strict", "--no-engine-strict", false),
        ("save-dev", "-D", true),
    ] {
        for operand in ["0", "unused-key"] {
            let arg = format!("{flag}={operand}");
            let value = ok(tmp.path(), &["get", key, &arg]);
            assert_eq!(
                value.trim(),
                format!("{key}={enabled}\n{operand}=undefined")
            );
        }
    }
}

#[test]
fn query_numeric_and_nullable_values() {
    let tmp = tempfile::tempdir().unwrap();
    for (key, raw, expected) in [
        ("fetch-retry-factor", "0x11", "17"),
        ("fetch-retry-mintimeout", "1e2", "100"),
        ("depth", "-2", "-2"),
        ("expires", "false", "null"),
        ("expect-result-count", "null", "null"),
        ("logs-max", "17", "17"),
    ] {
        let result = ok(tmp.path(), &["get", key, &format!("--{key}"), raw]);
        assert_eq!(result.trim(), expected, "{key}");
    }
}

#[test]
fn nullable_string_queries_do_not_read_protected_fields() {
    let tmp = tempfile::tempdir().unwrap();
    for key in [
        "cpu",
        "libc",
        "name",
        "os",
        "script-shell",
        "to",
        "node-options",
    ] {
        let flag = format!("--{key}");
        let value = ok(tmp.path(), &["get", key, &flag, "false"]);
        assert_eq!(value.trim(), "null", "{key}");
    }
    for key in [
        "_auth",
        "key",
        "cert",
        "otp",
        "password",
        "token-description",
    ] {
        let flag = format!("--{key}");
        let out = invoke(tmp.path(), &["get", key, &flag, "synthetic-private-value"]);
        assert!(!out.status.success(), "{key}");
        for stream in [&out.stdout, &out.stderr] {
            assert!(!String::from_utf8_lossy(stream).contains("synthetic-private-value"));
        }
    }
}

#[test]
fn negated_config_values_use_the_declared_type() {
    let tmp = tempfile::tempdir().unwrap();
    for (key, value, expected) in [
        ("depth", None, "null"),
        ("depth", Some("false"), "1"),
        ("depth", Some("3"), "3"),
        ("fetch-retries", None, "0"),
        ("fetch-retries", Some("false"), "1"),
        ("message", None, "false"),
        ("cpu", None, "null"),
        ("cpu", Some("x64"), "x64"),
        ("access", None, "null"),
        ("access", Some("public"), "public"),
    ] {
        let flag = format!("--no-{key}");
        let mut args = vec!["get", key, &flag];
        args.extend(value);
        assert_eq!(ok(tmp.path(), &args).trim(), expected, "{args:?}");
    }
}

#[test]
fn query_repeated_config_arrays_preserve_order() {
    let tmp = tempfile::tempdir().unwrap();
    for key in ["include", "omit", "noproxy", "package", "diff"] {
        let first = format!("--{key}=dev");
        let second = format!("--{key}");
        let result = ok(tmp.path(), &["get", key, &first, &second, "optional"]);
        assert_eq!(result.trim(), "dev,optional", "{key}");
    }
}

#[test]
fn config_paths_resolve_from_home_and_project_without_filesystem_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let root = tmp.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let root = tmp.path().to_path_buf();
    for key in ["edit-dir", "node-gyp", "init-module", "provenance-file"] {
        let flag = format!("--{key}");
        for (value, path) in [
            ("./missing/../tool", root.join("project/tool")),
            ("~/missing/../tool", root.join("tool")),
            ("../missing/../tool", root.join("tool")),
        ] {
            let out = ok(&root, &["get", key, &flag, value]);
            assert_eq!(Path::new(out.trim()), path, "{key} {value}");
        }
    }
}

#[test]
fn config_special_values_use_npm_coercions() {
    let tmp = tempfile::tempdir().unwrap();
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/config-switches.json")).unwrap();
    for (key, sample) in fixture["special"].as_object().unwrap() {
        let raw = sample[0].as_str().unwrap();
        let expected = sample[1].as_str().unwrap();
        let value = ok(tmp.path(), &["get", key, &format!("--{key}"), raw]);
        if key == "before" {
            let timestamp = modpkg_config::typed_field::timestamp;
            assert_eq!(timestamp(value.trim()), timestamp(expected));
        } else {
            assert_eq!(value.trim(), expected, "{key}");
        }
    }
}

#[test]
fn config_deprecation_notices_respect_log_level() {
    let tmp = tempfile::tempdir().unwrap();
    let args = ["get", "production", "--production"];
    let out = invoke(tmp.path(), &args);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"true\n");
    assert_eq!(
        out.stderr,
        b"mod warn config production Use `--omit=dev` instead.\n"
    );
    for level in ["silent", "error"] {
        let out = invoke(tmp.path(), &[&args[..], &["--loglevel", level]].concat());
        assert!(out.status.success());
        assert_eq!(out.stdout, b"true\n");
        assert!(out.stderr.is_empty(), "{out:?}");
    }
}

#[test]
fn json_list_keeps_string_scalars_numbers_and_singleton_arrays() {
    let tmp = tempfile::tempdir().unwrap();
    let text = ok(
        tmp.path(),
        &[
            "list",
            "--json",
            "--message=true",
            "--preid=null",
            "--tag-version-prefix=false",
            "--expires=17",
            "--orgs=demo",
            "--package=sample",
        ],
    );
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["message"], "true");
    assert_eq!(doc["preid"], "null");
    assert_eq!(doc["tag-version-prefix"], "false");
    assert_eq!(doc["expires"], 17);
    assert_eq!(doc["orgs"], serde_json::json!(["demo"]));
    assert_eq!(doc["package"], serde_json::json!(["sample"]));
}

#[test]
fn ini_literals_are_decoded_before_string_option_coercion() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("package.json"), "{}").unwrap();
    for rc in [root.join(".npmrc"), project.join(".npmrc")] {
        for q in ["", "'", "\""] {
            let fields =
                format!("message={q}true{q}\npreid={q}null{q}\ntag-version-prefix={q}false{q}\n");
            fs::write(&rc, fields).unwrap();
            let text = ok(root, &["list", "--json"]);
            let doc: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(doc["message"], true);
            assert_eq!(doc.get("preid"), Some(&Value::Null));
            assert_eq!(doc["tag-version-prefix"], false);
        }
        fs::remove_file(rc).unwrap();
    }
}

#[test]
fn ini_literal_coercion_precedes_string_trimming_and_uses_the_last_key() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "message=true\nmessage=\" true \"\npreid=' null '\ntag-version-prefix='\"false\"'\n",
    )
    .unwrap();
    let doc: Value = serde_json::from_str(&ok(root, &["list", "--json"])).unwrap();
    assert_eq!(doc["message"], "true");
    assert_eq!(doc.get("preid"), Some(&Value::Null));
    assert_eq!(doc["tag-version-prefix"], false);
}

#[test]
fn single_quoted_ini_numbers_are_json_values_before_string_coercion() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "message='17'\npreid=\"17\"\ntag-version-prefix=17\norgs[]='-2.5'\norgs[]='017'\n",
    )
    .unwrap();
    let doc: Value = serde_json::from_str(&ok(root, &["list", "--json"])).unwrap();
    assert_eq!(doc["message"], 17);
    assert_eq!(doc["preid"], "17");
    assert_eq!(doc["tag-version-prefix"], "17");
    assert_eq!(doc["orgs"], serde_json::json!([-2.5, "017"]));
}

#[test]
fn ini_arrays_preserve_scalar_types_and_empty_null_slots() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "package=true\norgs[]=one\norgs[]=null\norgs=\"false\"\ndiff=null\ndiff[]=two\n",
    )
    .unwrap();
    let doc: Value = serde_json::from_str(&ok(root, &["list", "--json"])).unwrap();
    assert_eq!(doc["package"], true);
    assert_eq!(doc["orgs"], serde_json::json!(["one", null, false]));
    assert_eq!(doc["diff"], serde_json::json!([null, "two"]));
    assert_eq!(ok(root, &["get", "orgs"]), "one,,false\n");
}

#[cfg(unix)]
#[test]
fn list_resolves_node_once_and_reuses_the_launcher_version() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let exe = root.join("node-runtime");
    fs::write(&exe, "#!/bin/sh\necho ran >> probe\necho v20.1.2\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&exe, bin.join("node")).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(&root)
        .env_clear()
        .env("HOME", &root)
        .env("PATH", &bin)
        .env("MODPKG_LAUNCHER_NODE_VERSION", "v24.0.1")
        .args(["config", "list"]);
    let launched = command.output().unwrap();
    assert!(launched.status.success(), "{launched:?}");
    let text = String::from_utf8(launched.stdout).unwrap();
    assert!(text.contains(&format!("; node bin location = {}\n", exe.display())));
    assert!(text.contains("; node version = v24.0.1\n"));
    assert!(!root.join("probe").exists());
    let direct = command
        .env_remove("MODPKG_LAUNCHER_NODE_VERSION")
        .output()
        .unwrap();
    assert!(direct.status.success(), "{direct:?}");
    let text = String::from_utf8(direct.stdout).unwrap();
    assert!(text.contains("; node version = v20.1.2\n"));
    assert_eq!(fs::read_to_string(root.join("probe")).unwrap(), "ran\n");
}

#[test]
fn config_get_keeps_option_shaped_keys_after_the_delimiter() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        ok(tmp.path(), &["get", "--", "-g", "-l", "--workspace", "tag"]),
        "-g=undefined\n-l=undefined\n--workspace=undefined\ntag=latest\n"
    );
}

#[test]
fn read_scope_and_force_from_the_active_layer() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "scope=user\nforce=true\n").unwrap();
    let out = invoke(root, &["get", "scope"]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"@user\n");
    assert_eq!(
        out.stderr,
        b"mod warn using --force Recommended protections disabled.\n"
    );
    let out = invoke(root, &["get", "scope", "--scope=@cli", "--no-force"]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"@cli\n");
    assert!(out.stderr.is_empty());
    let raw = ok(root, &["ls", "--json", "--scope=project", "--silent"]);
    let report: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(report["scope"], "@project");
    assert_eq!(
        fs::read_to_string(root.join(".npmrc")).unwrap(),
        "scope=user\nforce=true\n"
    );
}

#[test]
fn deprecated_sets_reject_empty_values_and_leave_the_file_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let rc = tmp.path().join(".npmrc");
    fs::write(&rc, "tag=original\n").unwrap();
    let messages: Value =
        serde_json::from_str(include_str!("../src/commands/config/deprecated.json")).unwrap();
    for (key, message) in messages.as_object().unwrap() {
        let empty = format!("{key}=");
        let args = ["--json", "--silent", "set", "tag=changed", &empty];
        let result = invoke(tmp.path(), &args);
        assert_eq!(result.status.code(), Some(1), "{key}");
        assert!(result.stderr.is_empty(), "{result:?}");
        let json: Value = serde_json::from_slice(&result.stdout).unwrap();
        let raw = message.as_str().unwrap().trim_end();
        assert_eq!(
            json["error"]["summary"],
            format!("The `{key}` option is deprecated, and cannot be set in this way{raw}")
        );
        assert_eq!(fs::read_to_string(&rc).unwrap(), "tag=original\n");
    }
    // The separate delete action remains available for removing obsolete keys.
    fs::write(&rc, "tag=original\nproduction=true\n").unwrap();
    ok(tmp.path(), &["delete", "production"]);
    assert_eq!(fs::read_to_string(&rc).unwrap(), "tag=original\n");
}

#[test]
fn list_dates_use_utc_milliseconds() {
    let tmp = tempfile::tempdir().unwrap();
    for (flag, input, iso) in [
        ("--before", "2025", "2025-01-01T00:00:00.000Z"),
        ("--enjoy-by", "2025-02", "2025-02-01T00:00:00.000Z"),
        (
            "--before",
            "2026-01-01T02:00:00.001+09:00",
            "2025-12-31T17:00:00.001Z",
        ),
    ] {
        let raw = ok(tmp.path(), &["ls", "--json", flag, input]);
        let json: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["before"], iso);
        let long = ok(tmp.path(), &["ls", "--long", flag, input]);
        let line = format!("before = {iso:?}");
        assert!(long.lines().any(|l| l == line), "{long}");
    }
}

#[test]
fn set_choice_validation_uses_the_npm_definition() {
    let tmp = tempfile::tempdir().unwrap();
    let rc = tmp.path().join(".npmrc");
    for value in ["restricted", "public", "private", "null"] {
        let result = invoke(tmp.path(), &["set", &format!("access={value}")]);
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "{result:?}"
        );
    }
    let result = invoke(tmp.path(), &["set", "access=foo"]);
    assert!(result.status.success());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert_eq!(
        stderr,
        format!(
            "mod warn invalid config access=\"foo\" set in {}\n\
             mod warn invalid config Must be one of: null, restricted, public, private\n\
             mod warn config omitting invalid config values\n",
            rc.display()
        )
    );
    assert_eq!(fs::read_to_string(&rc).unwrap(), "access=foo\n");
}

#[test]
fn exclusive_config_flags_report_the_second_key_first() {
    let tmp = tempfile::tempdir().unwrap();
    for (first, second, a, b) in [
        ("-P", "--no-save-dev", "save-prod", "save-dev"),
        ("-D", "-P", "save-dev", "save-prod"),
        (
            "--expect-result-count=0",
            "--expect-results",
            "expect-result-count",
            "expect-results",
        ),
    ] {
        let out = invoke(tmp.path(), &["get", "tag", first, second]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!(
                "Exit prior to config file resolving\ncause\n--{b} cannot be provided when using --{a}\n"
            )
        );
    }
}

#[test]
fn config_get_keeps_flag_shaped_string_and_list_values() {
    let tmp = tempfile::tempdir().unwrap();
    for (key, value) in [
        ("cpu", "--version"),
        ("name", "--versions"),
        ("libc", "--help"),
        ("os", "--json"),
        ("node-options", "--version"),
        ("package", "--version"),
        ("diff", "--usage"),
    ] {
        let text = ok(tmp.path(), &["get", key, &format!("--{key}"), value]);
        assert_eq!(text.trim(), value, "{key}");
    }
}

#[test]
fn invalid_set_names_never_echo_values_or_registry_keys() {
    let tmp = tempfile::tempdir().unwrap();
    for (name, summary) in [
        ("bad-option", "`bad-option` is not a valid npm option"),
        ("//example.invalid/:_unknown", "not a valid npm option"),
        ("secret-token", "not a valid npm option"),
    ] {
        let change = format!("{name}=sensitive-value");
        let out = invoke(tmp.path(), &["--json", "--silent", "set", &change]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stderr.is_empty());
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["error"]["summary"], summary);
        assert!(!tmp.path().join(".npmrc").exists());
    }
}

#[test]
fn json_lists_use_layer_then_insertion_order_after_redaction() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("etc")).unwrap();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(root.join("project/package.json"), "{}").unwrap();
    fs::write(
        root.join("etc/npmrc"),
        "init-license=MIT\nfetch-retries=3\n",
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "tag=user\n//example.invalid/:_authToken=hidden-value\naudit-level=high\n",
    )
    .unwrap();
    fs::write(root.join("project/.npmrc"), "save-prefix=~\nfund=false\n").unwrap();
    let text = ok(
        root,
        &[
            "ls",
            "--save-exact=false",
            "--json",
            "--tag=cli",
            "--save-exact=true",
        ],
    );
    assert!(!text.contains("hidden-value"));
    let json: Value = serde_json::from_str(&text).unwrap();
    let object = json.as_object().unwrap();
    let keys: Vec<_> = object.keys().map(String::as_str).take(9).collect();
    assert_eq!(
        keys,
        [
            "save-exact",
            "json",
            "tag",
            "save-prefix",
            "fund",
            "audit-level",
            "init-license",
            "fetch-retries",
            "access",
        ]
    );
    assert_eq!(json["tag"], "cli");
    assert_eq!(json["save-exact"], true);
    assert_eq!(json["save-prefix"], "");
    let inherited = ok(root, &["get", "save-prefix", "--no-save-exact"]);
    assert_eq!(inherited, "~\n");
    let exact = ok(root, &["get", "save-prefix", "--save-exact"]);
    assert_eq!(exact, "\n");
}

#[test]
fn flattened_dependency_flags_are_visible_in_both_config_views() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let options = [
        "--omit=dev",
        "--omit=peer",
        "--omit=peer",
        "--include=dev",
        "--legacy-bundling",
        "--silent",
    ];
    let mut get = vec!["get", "omit", "include", "install-strategy"];
    get.extend(options);
    assert_eq!(
        ok(root, &get),
        "omit=peer\ninclude=dev\ninstall-strategy=nested\n"
    );
    let mut list = vec!["ls", "--json"];
    list.extend(options);
    let json: Value = serde_json::from_str(&ok(root, &list)).unwrap();
    assert_eq!(json["omit"], serde_json::json!(["peer"]));
    assert_eq!(json["include"], serde_json::json!(["dev"]));
    assert_eq!(json["install-strategy"], "nested");
}

#[test]
fn set_keeps_first_assignment_order_and_escapes_ini_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let rc = root.join(".npmrc");
    ok(root, &["set", "tag=one", "audit=false", "tag=two"]);
    assert_eq!(fs::read_to_string(&rc).unwrap(), "tag=two\naudit=false\n");
    ok(root, &["set", "message=a;b#c", "tag=three", "all=true"]);
    assert_eq!(
        fs::read_to_string(&rc).unwrap(),
        "tag=three\naudit=false\nmessage=a\\;b\\#c\nall=true\n"
    );
    assert_eq!(ok(root, &["get", "message"]), "a;b#c\n");
    for (value, escaped) in [
        ("a=b", "\"a=b\""),
        ("[subject]", "\"[subject]\""),
        ("isn't", "isn't"),
        ("'quoted'", "\"'quoted'\""),
    ] {
        ok(root, &["set", "message", value]);
        assert_eq!(
            fs::read_to_string(&rc).unwrap(),
            format!("tag=three\naudit=false\nmessage={escaped}\nall=true\n")
        );
        assert_eq!(ok(root, &["get", "message"]).trim(), value);
    }
}

#[test]
fn deprecated_notices_use_first_declaration_order_per_layer() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(root.join("project/package.json"), "{}").unwrap();
    fs::write(
        root.join("project/.npmrc"),
        "init.version=1.2.0\ninit.license=MIT\n",
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "legacy-bundling=false\nglobal-style=false\n",
    )
    .unwrap();
    let out = invoke(
        root,
        &[
            "get",
            "cache-min",
            "--cache-min=2",
            "--cache-max=20",
            "--cache-min=3",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"3\n");
    let stderr = String::from_utf8(out.stderr).unwrap();
    let names: Vec<_> = stderr
        .lines()
        .map(|line| line.split_whitespace().nth(3).unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "cache-min",
            "cache-max",
            "init.version",
            "init.license",
            "legacy-bundling",
            "global-style",
        ]
    );
}

// npm/cli test/lib/commands/config.js: config list with publishConfig > local.
#[test]
fn publish_config_warnings_follow_declaration_order_and_log_level() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(
        root.join("project/package.json"),
        r#"{"publishConfig":{"z-extra":true,"a-extra":false,"access":"public"}}"#,
    )
    .unwrap();
    for level in ["warn", "error", "silent"] {
        let out = invoke(root, &["list", "--loglevel", level]);
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("access = \"public\""), "{text}");
        let log = String::from_utf8(out.stderr).unwrap();
        if level == "warn" {
            let z = log
                .find("Unknown publishConfig config \"z-extra\"")
                .unwrap();
            let a = log
                .find("Unknown publishConfig config \"a-extra\"")
                .unwrap();
            assert!(z < a, "{log}");
        } else {
            assert!(log.is_empty(), "{log}");
        }
    }
}

#[test]
fn long_listing_uses_one_blank_line_between_sections_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let plain = ok(root, &["list", "--long"]);
    assert!(plain.ends_with("long = true\n"), "{plain}");
    let manifest = root.join("project/package.json");
    fs::write(&manifest, r#"{"publishConfig":{"access":"public"}}"#).unwrap();
    let listed = ok(root, &["list", "--long"]);
    assert!(listed.starts_with(&format!("{plain}\n; \"publishConfig\" from ")));
    assert!(listed.ends_with("publish-time.\n\naccess = \"public\"\n"));
    fs::write(&manifest, r#"{"publishConfig":{}}"#).unwrap();
    let empty = ok(root, &["list", "--long"]);
    assert!(empty.ends_with("publish-time.\n"));
}

// npm 12.2.3 dispatches config after nopt resolves the effective workspace flags.
#[test]
fn config_workspace_dispatch_uses_bound_options_and_preserves_error_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for flags in [
        ["--workspaces", "--no-workspaces"],
        ["--workspaces", "false"],
        ["--package", "--workspace"],
    ] {
        assert_eq!(
            ok(
                root,
                &["get", "tag", "--silent", "--json", flags[0], flags[1]]
            ),
            "latest\n"
        );
    }
    let unsupported = "This command does not support workspaces.";
    let conflict = "Cannot use --no-workspaces and --workspace at the same time";
    let global = "Workspaces not supported for global packages";
    for (flags, summary, code) in [
        (vec!["--no-workspaces", "-w", "child"], conflict, None),
        (vec!["-g", "--workspaces"], global, None),
        (vec!["-w=child"], unsupported, Some("ENOWORKSPACES")),
        (
            vec!["--workspaces=true"],
            unsupported,
            Some("ENOWORKSPACES"),
        ),
    ] {
        let mut args = vec!["get", "tag", "--silent", "--json"];
        args.extend(flags);
        let output = invoke(root, &args);
        assert_eq!(output.status.code(), Some(1), "{args:?} {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let mut error = serde_json::json!({"summary":summary, "detail":""});
        if let Some(code) = code {
            error["code"] = code.into();
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            serde_json::json!({"error":error}),
            "{args:?}"
        );
    }
    let blocked = invoke(root, &["set", "tag=unsafe", "--workspaces", "--silent"]);
    assert!(!blocked.status.success());
    assert!(!root.join(".npmrc").exists());
}

#[test]
fn nullable_workspace_overrides_preserve_explicit_selectors_and_requested_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "workspaces=true\n").unwrap();
    for flags in [
        &["--workspaces=null"][..],
        &["--no-workspaces", "null"],
        &["--workspaces", "null"],
    ] {
        let mut args = vec!["get", "workspaces"];
        args.extend_from_slice(flags);
        assert_eq!(ok(root, &args), "null\n");
        args.extend(["-w", "member", "--silent", "--json"]);
        let out = invoke(root, &args);
        assert_eq!(out.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOWORKSPACES");
    }
    assert_eq!(
        ok(root, &["get", "workspaces", "--no-workspaces=tag", "false"]),
        "workspaces=false\ntag=latest\nfalse=undefined\n"
    );
}

#[test]
fn config_list_operands_keep_literal_short_options() {
    let tmp = tempfile::tempdir().unwrap();
    for (key, flag, value) in [
        ("package", "--package", "-g"),
        ("package", "--package", "-l"),
        ("noproxy", "--noproxy", "-g=false"),
    ] {
        let actual = ok(tmp.path(), &["get", key, flag, value]);
        assert_eq!(actual, format!("{value}\n"));
    }
    assert_eq!(ok(tmp.path(), &["get", "global", "-g"]), "true\n");
    assert_eq!(ok(tmp.path(), &["get", "long", "-l"]), "true\n");
    assert_eq!(ok(tmp.path(), &["get", "global", "-g=false"]), "false\n");
    ok(tmp.path(), &["set", "tag=local", "-g=false"]);
    assert_eq!(ok(tmp.path(), &["get", "tag"]), "local\n");
}

#[test]
fn config_set_warns_about_invalid_numbers_without_changing_saved_values() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".npmrc");
    for (field, warning) in [
        ("fetch-retries=many", "numeric value"),
        ("init-version=many", "full valid SemVer string"),
        ("umask=many", "octal number in range 0o000..0o777 (0..511)"),
        ("depth=many", "one of: null, numeric value"),
    ] {
        let output = invoke(tmp.path(), &["set", field]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("{field}\n"));
        let name = field.split_once('=').unwrap().0;
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            format!(
                "mod warn invalid config {name}=\"many\" set in {}\n\
                 mod warn invalid config Must be {warning}\n\
                 mod warn config omitting invalid config values\n",
                file.display()
            )
        );
        fs::remove_file(&file).unwrap();
    }
    for field in [
        "audit=maybe",
        "progress=1",
        "fetch-retries=0",
        "fetch-retry-factor=1.5",
        "depth=null",
    ] {
        let output = invoke(tmp.path(), &["set", field]);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("{field}\n"));
        fs::remove_file(&file).unwrap();
    }
    let protected = invoke(tmp.path(), &["set", "fetch-timeout=private-value"]);
    let log = String::from_utf8(protected.stderr).unwrap();
    assert!(log.contains("fetch-timeout=(protected)") && !log.contains("private-value"));
    fs::remove_file(&file).unwrap();
    for flag in ["--silent", "-s"] {
        let quiet = invoke(tmp.path(), &["set", "fetch-retries=many", flag]);
        assert!(
            quiet.status.success() && quiet.stderr.is_empty(),
            "{quiet:?}"
        );
        fs::remove_file(&file).unwrap();
    }
}

#[test]
fn invalid_read_options_use_lower_layers_and_validate_only_the_final_value() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "fetch-retries=8\n").unwrap();
    for (key, bad, expected, reason) in [
        ("fetch-retries", "many", "8", "numeric value"),
        ("lockfile-version", "4", "null", "one of: null, 1, 2, 3"),
        ("init-version", "1.2", "1.0.0", "full valid SemVer string"),
        (
            "umask",
            "0",
            "0",
            "octal number in range 0o000..0o777 (0..511)",
        ),
        ("depth", "many", "null", "one of: null, numeric value"),
        (
            "install-strategy",
            "other",
            "hoisted",
            "one of: hoisted, nested, shallow, linked",
        ),
    ] {
        let flag = format!("--{key}={bad}");
        let out = invoke(root, &["get", key, &flag]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "mod warn invalid config {key}={bad:?} set in command line options\n\
                 mod warn invalid config Must be {reason}\n"
            )
        );
        let quiet = invoke(root, &["get", key, &flag, "--silent"]);
        assert!(
            quiet.status.success() && quiet.stderr.is_empty(),
            "{quiet:?}"
        );
        assert_eq!(out.stdout, quiet.stdout);
    }
    let bad = "--fetch-retries=invalid-private-value";
    let good = "--fetch-retries=5";
    let out = invoke(root, &["get", "fetch-retries", good, bad]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"8\n");
    let warning = String::from_utf8(out.stderr).unwrap();
    assert!(warning.contains("(protected)") && !warning.contains("private"));
    let out = invoke(root, &["get", "fetch-retries", bad, good]);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"5\n");
}

#[test]
fn path_flags_distinguish_missing_operands_from_literal_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "edit-dir=./edits\n").unwrap();
    let out = invoke(root, &["get", "edit-dir", "--edit-dir"]);
    assert!(out.status.success());
    // The child's cwd resolves the macOS /var symlink. Only the existing
    // project directory is physical; neither requested leaf needs to exist.
    let project = root.join("project");
    #[cfg(unix)]
    let project = project.canonicalize().unwrap();
    assert_eq!(
        Path::new(String::from_utf8_lossy(&out.stdout).trim()),
        project.join("edits")
    );
    assert_eq!(out.stderr, b"mod warn invalid config edit-dir=true set in command line options\nmod warn invalid config Must be valid filesystem path\n");
    for arg in ["--no-edit-dir", "--edit-dir=false", "--edit-dir=null"] {
        let out = invoke(root, &["get", "edit-dir", arg]);
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(out.stdout, b"null\n");
    }
    let named = ok(root, &["get", "init-module", "--init-module=false"]);
    assert_eq!(Path::new(named.trim()), project.join("false"));
}

#[test]
fn config_url_options_accept_literal_alternatives_and_inherit_after_malformed_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "registry=https://registry.example.invalid/\n",
    )
    .unwrap();
    let out = invoke(root, &["get", "registry", "--registry=bad"]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"https://registry.example.invalid/\n");
    assert_eq!(out.stderr, b"mod warn invalid config registry=\"bad\" set in command line options\nmod warn invalid config Must be full url with \"http://\"\n");
    // npm/cli 7acc3775 workspaces/config/test/index.js, "load configs
    // from all files, cli, and env": invalid registry falls through.
    let args = ["get", "registry", "--registry=hello", "--color=always"];
    let out = invoke(root, &args);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"https://registry.example.invalid/\n");
    let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94minvalid config\x1b[39m";
    let warning = format!(
        "{prefix} registry=\"hello\" set in command line options\n\
         {prefix} Must be full url with \"http://\"\n"
    );
    assert_eq!(String::from_utf8(out.stderr).unwrap(), warning);
    for (key, flag, expected) in [
        ("proxy", "--no-proxy", "false\n"),
        ("https-proxy", "--no-https-proxy", "null\n"),
        ("https-proxy", "--https-proxy=false", "null\n"),
        ("init-author-url", "--init-author-url=", "\n"),
        (
            "registry",
            "--registry=https://example.invalid",
            "https://example.invalid/\n",
        ),
    ] {
        let out = invoke(root, &["get", key, flag]);
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(out.stdout, expected.as_bytes());
    }
    let out = invoke(root, &["get", "proxy", "--proxy=bad://u:nonpublic-value@"]);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("nonpublic-value"));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("nonpublic-value"));
}

#[test]
fn lockfile_version_preserves_string_choices_before_install_flattening() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "lockfile-version=2\n").unwrap();
    for (args, expected) in [
        (vec![], serde_json::json!("2")),
        (
            vec!["--lockfile-version=4", "--silent"],
            serde_json::json!("2"),
        ),
        (vec!["--lockfile-version=3"], serde_json::json!("3")),
        (vec!["--no-lockfile-version"], Value::Null),
        (vec!["--no-lockfile-version", "1"], serde_json::json!("1")),
    ] {
        let mut flags = vec!["list", "--json"];
        flags.extend(args);
        let output: Value = serde_json::from_str(&ok(root, &flags)).unwrap();
        assert_eq!(output.get("lockfile-version"), Some(&expected), "{flags:?}");
    }
}

#[test]
fn dependency_list_options_validate_each_value_without_falling_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".npmrc"), "omit[]=optional\n").unwrap();
    let out = invoke(
        root,
        &[
            "get",
            "omit",
            "--omit=bad",
            "--omit=peer",
            "--omit=bad",
            "--omit",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"peer\n");
    let warning = |value: &str| {
        format!(
            "mod warn invalid config omit={value} set in command line options\n\
         mod warn invalid config Must be one or more of: dev, optional, peer\n"
        )
    };
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        warning(r#""bad""#).repeat(2) + &warning("true")
    );
    let json = ok(
        root,
        &[
            "ls",
            "--json",
            "--silent",
            "--omit=dev,peer",
            "--include=prod",
            "--include=bad",
        ],
    );
    let doc: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(doc["omit"], serde_json::json!([]));
    assert_eq!(doc["include"], serde_json::json!(["prod"]));
}

#[test]
fn missing_choice_operands_are_distinct_from_explicit_empty_strings() {
    let tmp = tempfile::tempdir().unwrap();
    for (flag, display) in [
        ("--install-strategy", "true"),
        ("--install-strategy=", "\"\""),
    ] {
        let out = invoke(
            tmp.path(),
            &["get", "install-strategy", "--install-strategy=nested", flag],
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"hoisted\n");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "mod warn invalid config install-strategy={display} set in command line options\n\
             mod warn invalid config Must be one of: hoisted, nested, shallow, linked\n"
            )
        );
    }
}

#[test]
fn invalid_dependency_settings_warn_and_preserve_the_raw_assignment() {
    for (key, raw, choices) in [
        ("omit", "dev,peer", "dev, optional, peer"),
        ("omit", "prod", "dev, optional, peer"),
        ("include", "other", "prod, dev, optional, peer"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let field = format!("{key}={raw}");
        let out = invoke(tmp.path(), &["set", &field]);
        assert!(out.status.success(), "{out:?}");
        let path = tmp.path().join(".npmrc");
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{field}\n"));
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "mod warn invalid config {key}={raw:?} set in {}\n\
             mod warn invalid config Must be one or more of: {choices}\n\
             mod warn config omitting invalid config values\n",
                path.display()
            )
        );
    }
}

#[test]
fn negated_choices_consume_only_recognized_operands() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (key, value) in [("omit", "peer"), ("install-strategy", "nested")] {
        let flag = format!("--no-{key}");
        let out = invoke(root, &["get", key, &flag, value]);
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), value);
    }
    let out = invoke(root, &["get", "omit", "--no-omit=bad"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"omit=\nbad=undefined\n");
    assert_eq!(out.stderr, b"mod warn invalid config omit=false set in command line options\nmod warn invalid config Must be one or more of: dev, optional, peer\n");
    let out = invoke(root, &["get", "access", "--no-access"]);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"null\n");
}

#[test]
fn nonfinite_numeric_settings_use_js_get_and_list_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join(".npmrc"),
        "cache-max=Infinity\nfetch-retries=+Infinity\nfetch-timeout=1e400\n",
    )
    .unwrap();
    let fields = ["cache-max", "fetch-retries", "fetch-timeout", "depth"];
    let mut args = vec!["get", "--silent", "--depth=-Infinity"];
    args.extend(fields);
    assert_eq!(
        ok(root, &args),
        "cache-max=Infinity\nfetch-retries=Infinity\nfetch-timeout=Infinity\ndepth=-Infinity\n"
    );
    let listing = ok(root, &["list", "--silent", "--depth=-Infinity"]);
    let json: Value = serde_json::from_str(&ok(
        root,
        &["list", "--json", "--silent", "--depth=-Infinity"],
    ))
    .unwrap();
    for key in fields {
        assert!(listing.lines().any(|line| line == format!("{key} = null")));
        assert_eq!(json.get(key), Some(&Value::Null));
    }
}

#[test]
fn config_get_binds_unknown_flags_without_consuming_unrelated_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (arg, expected) in [
        ("--example-option", "true\n"),
        ("--no-example-option", "false\n"),
        ("--example-option=public", "public\n"),
    ] {
        assert_eq!(ok(root, &["get", "example-option", arg]), expected);
    }
    assert_eq!(
        ok(
            root,
            &[
                "--example-option=one",
                "get",
                "example-option",
                "--example-option=two"
            ]
        ),
        "one,two\n"
    );
    let out = invoke(root, &["get", "tag", "--example-option", "demo-2"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"tag=latest\ndemo-2=undefined\n");
    assert_eq!(
        out.stderr,
        b"mod warn \"demo-2\" is being parsed as a normal command line argument.\n"
    );
    for args in [
        ["get", "example-token", "--example-token=nonpublic-value"],
        ["set", "tag=changed", "--example-option=nonpublic-value"],
        ["--example-option=nonpublic-value", "set", "tag=changed"],
    ] {
        let out = invoke(root, &args);
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("nonpublic-value"));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("nonpublic-value"));
    }
    assert!(!root.join(".npmrc").exists());
}

#[test]
fn set_alias_rejects_unknown_flags_before_editing_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".npmrc");
    fs::write(&file, "tag=original\n").unwrap();
    for args in [
        ["set", "tag=changed", "--example-option=nonpublic-value"],
        ["--example-option=nonpublic-value", "set", "tag=changed"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("npm_config_userconfig", &file)
            .args(args)
            .args(["--silent", "--json"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty());
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["error"]["code"], "EUNKNOWNCONFIG");
        assert!(!result.to_string().contains("nonpublic-value"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "tag=original\n");
    }
}

#[test]
fn leading_bare_config_flags_warn_for_the_original_alias() {
    let tmp = tempfile::tempdir().unwrap();
    for command in ["config", "c"] {
        for (arg, expected) in [
            ("--example-option", "true\n"),
            ("--no-example-option", "false\n"),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(tmp.path())
                .env("HOME", tmp.path())
                .env("USERPROFILE", tmp.path())
                .env("npm_config_loglevel", "warn")
                .args([arg, command, "get", "example-option"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(out.stdout, expected.as_bytes());
            assert_eq!(
                String::from_utf8(out.stderr).unwrap(),
                format!(
                    "mod warn \"{command}\" is being parsed as a normal command line argument.\n"
                )
            );
        }
    }
}

#[test]
fn replacement_host_cli_values_remain_strings_in_config_list() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join(".npmrc"), "replace-registry-host=false\n").unwrap();
    for (flags, expected) in [
        (&[][..], Value::Bool(false)),
        (&["--replace-registry-host"][..], Value::from("true")),
        (&["--no-replace-registry-host"][..], Value::from("false")),
        (
            &["--no-replace-registry-host=false"][..],
            Value::from("true"),
        ),
        (
            &["--no-replace-registry-host", "never"][..],
            Value::from("never"),
        ),
        (
            &["--replace-registry-host", "--offline"][..],
            Value::from("--offline"),
        ),
        (&["--replace-registry-host=null"][..], Value::from("null")),
        (&["--replace-registry-host="][..], Value::from("")),
    ] {
        let mut args = vec!["ls", "--json"];
        args.extend_from_slice(flags);
        let raw = ok(tmp.path(), &args);
        let list: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(list["replace-registry-host"], expected, "{flags:?}");
    }
}

#[test]
fn config_before_reset_overrides_and_invalid_dates_reveal_inherited_values() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join(".npmrc"), "before=2024-08-01\n").unwrap();
    for flags in [
        &["--no-before"][..],
        &["--before=false"],
        &["--enjoy-by=false"],
        &["--before=2025", "--no-before"],
    ] {
        let mut args = vec!["ls", "--json"];
        args.extend_from_slice(flags);
        let out = invoke(tmp.path(), &args);
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        let list: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(list.get("before"), Some(&Value::Null));
    }
    for (flag, value) in [("--before", "true"), ("--before=never", "\"never\"")] {
        let out = invoke(tmp.path(), &["ls", "--json", flag]);
        assert!(out.status.success());
        let list: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(list["before"], "2024-08-01T00:00:00.000Z");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            stderr,
            format!(
                "mod warn invalid config before={value} set in command line options\nmod warn invalid config Must be one of: null, valid Date string\n"
            )
        );
    }
}

#[test]
fn diagnostic_settings_remain_visible_to_get_and_list() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("project");
    for (raw, expected) in [
        ("--logs-max=0x10", "16\n"),
        ("--logs-max=2e1", "20\n"),
        ("--logs-max=1.5", "1.5\n"),
        ("--logs-max=Infinity", "Infinity\n"),
        ("--logs-max", "1\n"),
    ] {
        assert_eq!(ok(tmp.path(), &["get", "logs-max", raw]), expected);
    }
    let list = ok(
        tmp.path(),
        &["--logs-max=0", "--json", "ls", "--logs-dir=./logs"],
    );
    let config: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(config["logs-max"], 0);
    // Unix getcwd resolves the temporary directory's symlinks. The logs
    // directory itself need not exist when --logs-max=0.
    #[cfg(unix)]
    let cwd = cwd.canonicalize().unwrap();
    assert_eq!(
        config["logs-dir"],
        cwd.join("logs").to_string_lossy().as_ref()
    );
    let result = invoke(tmp.path(), &["get", "logs-max", "--logs-max=bad"]);
    assert!(result.status.success());
    assert_eq!(result.stdout, b"10\n");
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("Must be numeric value")
    );
}

#[test]
fn timing_uses_the_same_explicit_boolean_for_dispatch_and_config() {
    for (flag, operand, expected) in [
        ("--timing", "false", false),
        ("--timing", "true", true),
        ("--no-timing", "false", true),
        ("--no-timing", "true", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .args([
                flag,
                operand,
                "config",
                "get",
                "timing",
                "--silent",
                "--logs-dir=logs",
            ])
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("{expected}\n")
        );
        let timed = fs::read_dir(tmp.path().join("logs")).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with("-timing.json")
        });
        assert_eq!(timed, expected);
    }
}

#[test]
fn loglevel_aliases_expand_before_nopt_negation_and_value_lookahead() {
    let tmp = tempfile::tempdir().unwrap();
    for (flag, expected) in [
        ("--silent=false", "loglevel=silent\nfalse=undefined\n"),
        ("--quiet=true", "loglevel=warn\ntrue=undefined\n"),
        ("-s=tag", "loglevel=silent\ntag=latest\n"),
        ("-q=tag", "loglevel=warn\ntag=latest\n"),
    ] {
        assert_eq!(ok(tmp.path(), &["get", "loglevel", flag]), expected);
    }
    assert_eq!(ok(tmp.path(), &["get", "silent", "--no-silent"]), "false\n");
    assert_eq!(
        ok(tmp.path(), &["get", "quiet", "--no-quiet=false"]),
        "true\n"
    );
    assert_eq!(
        ok(tmp.path(), &["get", "loglevel", "--silent", "--no-silent"]),
        "silent\n"
    );
}

// npm/cli 7acc3775 test/lib/commands/config.js "config get single key",
// "config set key" and "config delete single key" run after the owner
// check in lib/npm.js, including when the destination is project config.
#[test]
fn developer_engines_block_config_writes_and_reads_before_dispatch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let manifest = r#"{"name":"app","devEngines":{"cpu":{"name":"impossible"}}}"#;
    fs::write(project.join("package.json"), manifest).unwrap();
    let rc = project.join(".npmrc");
    let original = "tag=stable\n";
    fs::write(&rc, original).unwrap();
    for args in [
        &["get", "tag"][..],
        &["list"],
        &["set", "tag=next", "--location=project"],
        &["delete", "tag", "--location=project"],
    ] {
        let out = invoke(root, args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("mod error code EBADDEVENGINES"), "{err}");
        assert!(out.stdout.is_empty(), "{args:?} {out:?}");
        assert_eq!(fs::read_to_string(&rc).unwrap(), original);
    }
    let out = invoke(root, &["get", "tag", "--force"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "stable");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("mod warn EBADDEVENGINES"), "{err}");
    assert_eq!(ok(root, &["get", "tag", "--global"]).trim(), "latest");
    assert_eq!(fs::read_to_string(rc).unwrap(), original);
}

// npm/cli 7acc3775 lib/commands/config.js keyValues and del, extending
// test/lib/commands/config.js "config delete multiple keys".
#[test]
fn config_trims_assignments_but_deletes_only_literal_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let user = root.join(".npmrc");
    let assignment = "\u{feff}tag\u{feff}=\u{feff}beta\u{feff}";
    let audit = "\u{feff}false\u{feff}";
    ok(root, &["set", assignment, "audit", audit]);
    let original = fs::read(&user).unwrap();
    let values = ok(root, &["get", "tag", "audit"]);
    assert_eq!(values, "tag=beta\naudit=false\n");
    let padded = "\u{feff}audit\u{feff}";
    ok(root, &["delete", " tag ", padded]);
    assert_eq!(fs::read(&user).unwrap(), original);
    ok(root, &["delete", "tag", padded]);
    assert_eq!(fs::read_to_string(user).unwrap(), "audit=false\n");
}

// npm/cli 7acc3775 nopt-lib.js clean, config.js get and display.js.
// The CLI trims BOM but preserves NEXT LINE inside a string option.
#[test]
fn config_get_normalizes_mixed_and_list_options_before_terminal_output() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |c: char| {
        let browser = format!("--browser={c}false{c}");
        let depth = format!("--depth={c}Infinity{c}");
        let omit = format!("--omit={c}dev{c}");
        let kind = format!("--init-type={c}module{c}");
        let mut args = vec!["get", "browser", "depth", "omit", "init-type"];
        args.extend([browser.as_str(), &depth, &omit, &kind]);
        invoke(tmp.path(), &args)
    };
    let bom = run('\u{feff}');
    assert!(bom.status.success(), "{bom:?}");
    assert!(bom.stderr.is_empty(), "{bom:?}");
    assert_eq!(
        bom.stdout.as_slice(),
        b"browser=false\ndepth=Infinity\nomit=dev\ninit-type=module\n"
    );
    let nel = run('\u{85}');
    assert!(nel.status.success(), "{nel:?}");
    let stderr = String::from_utf8(nel.stderr).unwrap();
    assert!(stderr.contains("invalid config depth="), "{stderr}");
    assert!(stderr.contains("invalid config omit="), "{stderr}");
    assert_eq!(
        nel.stdout.as_slice(),
        b"browser=true\ndepth=null\nomit=\ninit-type=^Emodule^E\n"
    );
}

// npm/cli 7acc3775 nopt type-defs.js validateBoolean, config.js get
// and list. JSON.stringify and String use the same finite numbers.
#[test]
fn config_reads_use_javascript_numbers_and_escape_list_controls() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |action: &[&str]| {
        let mut args = action.to_vec();
        args.extend([
            "--browser=0x0",
            "--fetch-retries=1e-7",
            "--depth=1e21",
            "--logs-max=-0.0",
            "--init-type=x\u{85}y",
        ]);
        ok(tmp.path(), &args)
    };
    let keys = ["get", "browser", "fetch-retries", "depth", "logs-max"];
    assert_eq!(
        run(&keys),
        "browser=false\nfetch-retries=1e-7\ndepth=1e+21\nlogs-max=0\n"
    );
    let list = run(&["list"]);
    let json = run(&["list", "--json"]);
    let data: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(data["init-type"], "x^Ey");
    for (key, value) in [
        ("browser", "false"),
        ("fetch-retries", "1e-7"),
        ("depth", "1e+21"),
        ("logs-max", "0"),
        ("init-type", r#""x^Ey""#),
    ] {
        let text = format!("{key} = {value}");
        assert!(list.lines().any(|line| line == text), "{text}");
        let field = format!(r#""{key}": {value}"#);
        assert!(json.contains(&field), "{field}");
    }
}

// npm/cli 7acc3775 workspaces/config/lib/index.js #checkDeprecated and
// lib/utils/display.js repeat the entire warning prefix on each line.
#[test]
fn multiline_deprecations_style_even_the_blank_separator() {
    let tmp = tempfile::tempdir().unwrap();
    let args = ["get", "optional", "--no-optional", "--color=always"];
    let out = invoke(tmp.path(), &args);
    assert!(out.status.success(), "{out:?}");
    let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94mconfig\x1b[39m";
    let stderr = String::from_utf8(out.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 4, "{stderr}");
    assert!(lines.iter().all(|line| line.starts_with(prefix)));
    assert_eq!(lines[2], prefix);
    assert!(lines[0].contains("optional Use `--omit=optional`"));
    assert!(lines[3].contains("Default value does install optional deps"));
}
