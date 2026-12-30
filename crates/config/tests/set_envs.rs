//! Direct ports of npm/cli workspaces/config/test/set-envs.js.
use modpkg_config::{Config, Executables};
use std::{collections::BTreeMap, fs, path::Path};

type Env = BTreeMap<String, String>;
const EXE: Executables<'static> = Executables {
    npm: "mod",
    node: "node",
    node_gyp: "node-gyp.js",
};
fn options(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}
fn load(root: &Path, environment: &[(&str, &str)], cli: &[(&str, &str)]) -> Config {
    let mut env = options(environment);
    env.insert("EDITOR".into(), "vim".into());
    env.insert("HOME".into(), root.join("home").display().to_string());
    env.insert("PREFIX".into(), root.join("global").display().to_string());
    Config::load_from(root, &env, &options(cli), None).unwrap()
}
fn extras(root: &Path) -> Env {
    let mut env = options(&[
        ("NODE", "node"),
        ("EDITOR", "vim"),
        ("npm_config_node_gyp", "node-gyp.js"),
        ("npm_config_npm_version", "unknown"),
        ("npm_execpath", "mod"),
        ("npm_node_execpath", "node"),
    ]);
    for (key, path) in [
        ("INIT_CWD", root.to_path_buf()),
        ("HOME", root.join("home")),
        ("npm_config_global_prefix", root.join("global")),
        ("npm_config_local_prefix", root.to_path_buf()),
    ] {
        env.insert(key.into(), path.display().to_string());
    }
    env
}
#[test]
fn child_environment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let base = extras(root);
    let exports = |environment: &[(&str, &str)], cli: &[(&str, &str)]| {
        let cfg = load(root, environment, cli);
        let mut out = options(&[("INIT_CWD", "old")]);
        cfg.set_envs(&mut out, root, EXE);
        out
    };
    assert_eq!(exports(&[], &[]), base);
    for (key, env_key, env_value, cli_value, reset_value, cli_expected, reset_expected) in [
        (
            "call",
            "npm_config_call",
            "me, maybe",
            "me, maybe",
            "",
            "me, maybe",
            "",
        ),
        (
            "omit",
            "npm_config_omit",
            "optional\n\npeer",
            "dev\n\noptional",
            "",
            "dev\n\noptional",
            "",
        ),
        (
            "audit",
            "npm_config_audit",
            "false",
            "false",
            "true",
            "",
            "true",
        ),
    ] {
        assert_eq!(exports(&[(env_key, env_value)], &[]), base);
        let mut expected = base.clone();
        expected.insert(env_key.into(), cli_expected.into());
        assert_eq!(exports(&[], &[(key, cli_value)]), expected);
        expected.insert(env_key.into(), reset_expected.into());
        assert_eq!(
            exports(&[(env_key, env_value)], &[(key, reset_value)]),
            expected
        );
    }
    let mut expected = base;
    expected.insert("NODE_OPTIONS".into(), "some options for node".into());
    expected.insert(
        "npm_config_node_options".into(),
        "some options for node".into(),
    );
    expected.insert("npm_config_call".into(), "".into());
    assert_eq!(
        exports(
            &[("npm_config_call", "me, maybe")],
            &[("call", ""), ("node-options", "some options for node")]
        ),
        expected
    );
}

#[test]
fn never_export_persistent_policy_or_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("home")).unwrap();
    fs::write(
        root.join("home/.npmrc"),
        "allow-scripts=canvas\n//example.invalid/:_authToken=test-private\npassword=private\n",
    )
    .unwrap();
    fs::write(
        root.join(".npmrc"),
        "node-options=project-specific\nrandom-secret=test-private\nnpm-version=test-private\n",
    )
    .unwrap();
    let mut child = Env::new();
    let cfg = load(root, &[], &[("include-workspace-root", "true")]);
    cfg.set_envs(&mut child, root, EXE);
    assert_eq!(child, extras(root));
    child.insert("npm_config_allow_scripts".into(), "sharp".into());
    let cfg = load(root, &[("npm_config_allow_scripts", "sharp")], &[]);
    cfg.set_envs(&mut child, root, EXE);
    assert_eq!(child["npm_config_allow_scripts"], "sharp");
}
#[test]
fn explicit_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let input = Env::new();
    let cfg = Config::load_from(root, &input, &options(&[("fund", "false")]), None).unwrap();
    assert!(input.is_empty());
    let mut child = Env::new();
    cfg.set_envs(&mut child, root, EXE);
    assert_eq!(child["npm_config_fund"], "");
    assert_eq!(child["npm_execpath"], "mod");
}

#[test]
fn lifecycle_editor_uses_the_callers_default() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "editor=project-editor\n").unwrap();
    let fallback = if cfg!(windows) {
        r"C:\Windows\notepad.exe"
    } else {
        "vi"
    };
    for (editor, visual, expected) in [
        ("vim", "mate", "vim"),
        ("", "mate", "mate"),
        ("", "", fallback),
    ] {
        let mut input = options(&[
            ("EDITOR", editor),
            ("VISUAL", visual),
            ("SYSTEMROOT", r"C:\Windows"),
        ]);
        input.insert("HOME".into(), root.join("home").display().to_string());
        let cfg = Config::load_from(root, &input, &Env::new(), None).unwrap();
        let mut child = Env::new();
        cfg.set_script_config(&mut child);
        assert_eq!(child["EDITOR"], expected);
        assert!(!child.contains_key("npm_config_editor"));
    }
}

#[test]
fn cli_default_resets_compare_the_effective_layer_below_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("home")).unwrap();
    fs::write(root.join("home/.npmrc"), "ignore-scripts=true\n").unwrap();
    fs::write(root.join(".npmrc"), "save-exact=true\nfund=false\n").unwrap();
    let cli = [
        ("ignore-scripts", "false"),
        ("save-exact", "false"),
        ("fund", "true"),
        ("if-present", "true"),
    ];
    let mut child = Env::new();
    load(root, &[], &cli).set_script_config(&mut child);
    assert_eq!(child["npm_config_ignore_scripts"], "");
    assert_eq!(child["npm_config_save_exact"], "");
    assert_eq!(child["npm_config_fund"], "true");
    assert!(!child.contains_key("npm_config_if_present"));

    let mut child = Env::new();
    load(root, &[("npm_config_fund", "true")], &cli).set_script_config(&mut child);
    assert!(!child.contains_key("npm_config_fund"));
}

#[test]
fn empty_dependency_filters_only_export_when_resetting_an_inherited_list() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (key, variable) in [
        ("omit", "npm_config_omit"),
        ("include", "npm_config_include"),
    ] {
        for (inherited, expected) in [("", None), ("dev", Some(""))] {
            let source = if inherited.is_empty() {
                String::new()
            } else {
                format!("{key}[]={inherited}\n")
            };
            fs::write(root.join(".npmrc"), source).unwrap();
            let cfg = load(root, &[], &[(key, "")]);
            assert!(cfg.get_all(key).is_empty());
            let mut out = Env::new();
            cfg.set_envs(&mut out, root, EXE);
            assert_eq!(out.get(variable).map(String::as_str), expected);
        }
    }
}

#[test]
fn scope_is_exported_before_flattening_with_resets_and_interpolation_guards() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (project, cli, expected) in [
        ("", None, None),
        ("", Some(""), None),
        ("scope=demo\n", None, Some("demo")),
        ("scope=demo\n", Some("@other"), Some("@other")),
        ("scope=demo\n", Some(""), Some("")),
        ("scope=${TEST_SCOPE}\n", None, None),
    ] {
        fs::write(root.join(".npmrc"), project).unwrap();
        let flags = cli.map(|value| ("scope", value));
        let cfg = load(root, &[("TEST_SCOPE", "demo")], flags.as_slice());
        let mut child = Env::new();
        cfg.set_script_config(&mut child);
        assert_eq!(
            child.get("npm_config_scope").map(String::as_str),
            expected,
            "{project:?}, {cli:?}"
        );
    }
}

// npm/cli 7acc3775 workspaces/config/test/set-envs.js "boolean edition"
// and test/lib/commands/init.js "false init-private is forwarded".
#[test]
fn init_private_exports_the_effective_boolean_only_when_needed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let key = "npm_config_init_private";
    let disabled = [("init-private", "false")];
    for cli in [&[][..], &disabled] {
        let mut child = Env::new();
        load(root, &[], cli).set_script_config(&mut child);
        assert!(!child.contains_key(key));
    }
    fs::write(root.join(".npmrc"), "init-private=true\n").unwrap();
    let mut child = Env::new();
    load(root, &[], &[]).set_script_config(&mut child);
    assert_eq!(child[key], "true");
    let mut reset = Env::new();
    load(root, &[], &disabled).set_script_config(&mut reset);
    assert_eq!(reset[key], "");
}

// npm/cli 7acc3775 workspaces/config/lib/set-envs.js serializes numeric
// choices and explicitly resets inherited settings with an empty string.
#[test]
fn lockfile_version_exports_choices_and_null_resets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "lockfile-version=2\n").unwrap();
    for (choice, expected) in [("3", "3"), ("null", "")] {
        let mut child = Env::new();
        load(root, &[], &[("lockfile-version", choice)]).set_script_config(&mut child);
        assert_eq!(child["npm_config_lockfile_version"], expected);
    }
}

// npm/cli 7acc3775 workspaces/config/lib/set-envs.js exports non-default
// platform strings, including an empty override of lower-layer settings.
#[test]
fn platform_overrides_and_resets_reach_script_children() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "os=linux\ncpu=arm64\nlibc=musl\n").unwrap();
    let mut child = Env::new();
    load(root, &[], &[]).set_script_config(&mut child);
    assert_eq!(child["npm_config_os"], "linux");
    assert_eq!(child["npm_config_cpu"], "arm64");
    assert_eq!(child["npm_config_libc"], "musl");

    let cli = [("os", "null"), ("cpu", "x64"), ("libc", "")];
    let mut child = Env::new();
    load(root, &[], &cli).set_script_config(&mut child);
    assert_eq!(child["npm_config_os"], "");
    assert_eq!(child["npm_config_cpu"], "x64");
    assert_eq!(child["npm_config_libc"], "");
}

// npm/cli 7acc3775 config definitions depth and set-envs.js.
#[test]
fn depth_exports_numeric_zero_and_explicit_resets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "depth=2\n").unwrap();
    for (value, expected) in [("0", "0"), ("4", "4"), ("null", "")] {
        let mut child = Env::new();
        load(root, &[], &[("depth", value)]).set_script_config(&mut child);
        assert_eq!(child["npm_config_depth"], expected);
    }
}

// npm/cli 7acc3775 workspaces/config/test/set-envs.js "boolean edition".
// Strictness is exported, while allow-scripts itself has envExport: false.
#[test]
fn strict_settings_reach_children_without_the_approval_list() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for key in ["strict-allow-scripts", "strict-npmrc"] {
        let name = format!("npm_config_{}", key.replace('-', "_"));
        let mut child = Env::new();
        let flags = [(key, "true"), ("allow-scripts", "demo")];
        load(root, &[], &flags).set_script_config(&mut child);
        assert_eq!(child[&name], "true");
        assert!(!child.contains_key("npm_config_allow_scripts"));
        let mut reset = Env::new();
        fs::write(root.join(".npmrc"), format!("{key}=true\n")).unwrap();
        load(root, &[], &[(key, "false")]).set_script_config(&mut reset);
        assert_eq!(reset[&name], "");
    }
}

// npm/cli 7acc3775 workspaces/config/lib/set-envs.js exports changed
// template settings and CLI resets, but skips unchanged npm defaults.
#[test]
fn initializer_fields_follow_npmrc_and_command_line_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let defaults = [
        ("init-license", ""),
        ("init-type", "commonjs"),
        ("init-version", "1.0.0"),
    ];
    let mut child = Env::new();
    load(root, &[], &defaults).set_script_config(&mut child);
    for (key, _) in defaults {
        let name = format!("npm_config_{}", key.replace('-', "_"));
        assert!(!child.contains_key(&name), "{name}");
    }
    let config = "init-license=MIT\ninit-type=module\ninit-version=2.3.4\n";
    fs::write(root.join(".npmrc"), config).unwrap();
    load(root, &[], &[]).set_script_config(&mut child);
    assert_eq!(child["npm_config_init_license"], "MIT");
    assert_eq!(child["npm_config_init_type"], "module");
    assert_eq!(child["npm_config_init_version"], "2.3.4");
    let mut reset = Env::new();
    load(root, &[], &defaults).set_script_config(&mut reset);
    for (key, value) in defaults {
        let name = format!("npm_config_{}", key.replace('-', "_"));
        assert_eq!(reset[&name], value, "{name}");
    }
}
