//! Compare Queryable's scalar sentinel, field arrays and JS property coercion
//! with npm/cli lib/commands/pkg.js and lib/utils/queryable.js.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn compare(original: &str, args: &[&str], fail: bool) -> (String, String) {
    invoke(original, &["pkg"], args, fail)
}

fn invoke(original: &str, prefix: &[&str], args: &[&str], fail: bool) -> (String, String) {
    invoke_with_members(original, prefix, args, fail, &[])
}

fn invoke_with_members(
    original: &str,
    prefix: &[&str],
    args: &[&str],
    fail: bool,
    members: &[(&str, &str)],
) -> (String, String) {
    let run = |mut cmd: Command| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let manifest = root.join("package.json");
        fs::create_dir(&root).unwrap();
        fs::write(&manifest, original).unwrap();
        for &(directory, name) in members {
            let path = root.join("packages").join(directory);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("package.json"), json!({"name":name}).to_string()).unwrap();
        }
        cmd.current_dir(root).env_clear();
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
                cmd.env(key, value);
            }
        }
        let output = cmd
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .env("npm_config_userconfig", tmp.path().join("user.npmrc"))
            .env("npm_config_globalconfig", tmp.path().join("global.npmrc"))
            .args(prefix)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(i32::from(fail)),
            "{args:?}: {output:?}"
        );
        let stored = fs::read_to_string(&manifest).unwrap();
        if fail {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("EUSAGE"),
                "{output:?}"
            );
            assert_eq!(stored, original);
        } else {
            assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
        }
        (String::from_utf8(output.stdout).unwrap(), stored)
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(actual, run(npm), "{args:?}");
    }
    actual
}

// npm/cli 7acc3775 test/lib/commands/pkg.js: workspaces > get json.
#[test]
fn workspace_json_requires_consecutive_names_in_selection_order() {
    let original = r#"{"name":"root","workspaces":["packages/app-@(api|web)"]}"#;
    for (second, expected) in [
        ("1", json!([{"name":"0"},{"name":"1"}])),
        ("2", json!({"0":{"name":"0"},"2":{"name":"2"}})),
    ] {
        let members = [
            ("app-api", "0"),
            ("app-web", second),
            ("app-other", "extra"),
        ];
        let (stdout, stored) = invoke_with_members(
            original,
            &["pkg"],
            &["get", "--workspaces", "--json"],
            false,
            &members,
        );
        assert_eq!(serde_json::from_str::<Value>(&stdout).unwrap(), expected);
        assert_eq!(stored, original);
    }
}

#[test]
fn empty_value_is_invalid_but_json_empty_string_and_equal_signs_are_values() {
    let initial = r#"{"name":"demo"}"#;
    for invalid in ["a=", "=missing", ""] {
        compare(initial, &["set", "x=partial", invalid], true);
    }
    let (_, stored) = compare(initial, &["set", "--json", r#"x="""#], false);
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap()["x"], "");
    let (_, stored) = compare(initial, &["set", "x===q"], false);
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap()["x"], "==q");
}

#[test]
fn empty_get_field_is_a_literal_property_and_not_the_all_fields_sentinel() {
    let initial = r#"{"name":"demo","version":"1.0.0"}"#;
    let (empty, stored) = compare(initial, &["get", "--json", ""], false);
    assert_eq!(empty, "{}\n");
    assert_eq!(stored, initial);
    let (selected, _) = compare(
        r#"{"name":"demo","":"present"}"#,
        &["get", "--json", "", "name"],
        false,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&selected).unwrap(),
        json!({"":"present","name":"demo"})
    );
}

#[test]
fn numeric_set_keys_round_and_format_like_javascript_numbers() {
    let original = r#"{"name":"demo","config":{"mode":"keep"}}"#;
    let (_, stored) = compare(
        original,
        &[
            "set",
            "config[1.50]=fraction",
            "config[1e21]=large",
            "config[9007199254740993]=rounded",
            "config.=empty",
        ],
        false,
    );
    let object: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        object["config"],
        json!({"0":"empty","mode":"keep","1.5":"fraction","1e+21":"large","9007199254740992":"rounded"})
    );
    let (projection, _) = compare(
        &stored,
        &["get", "--json", "config[1.50]", "config[1.5]", "config[0]"],
        false,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&projection).unwrap(),
        json!({"config[1.5]":"fraction","config[0]":"empty"})
    );
    let (_, deleted) = compare(
        &stored,
        &[
            "delete",
            "config[1.50]",
            "config[1e21]",
            "config[9007199254740993]",
            "config.",
        ],
        false,
    );
    assert_eq!(deleted, original);
}

#[test]
fn package_values_never_select_a_pkg_action_or_swallow_literal_fields() {
    let original = r#"{"name":"demo","--package":"literal"}"#;
    for (prefix, args) in [
        (&["--package", "set", "pkg"][..], &["get", "name"][..]),
        (&["pkg"][..], &["--package", "set", "get", "name"][..]),
        (
            &["pkg"][..],
            &["--package=delete", "get", "--package", "fix", "name"][..],
        ),
    ] {
        let (stdout, stored) = invoke(original, prefix, args, false);
        assert_eq!(stdout, "demo\n");
        assert_eq!(stored, original);
    }
    let (literal, stored) = compare(original, &["get", "--", "--package"], false);
    assert_eq!(literal, "literal\n");
    assert_eq!(stored, original);
}

#[test]
fn radix_keys_above_the_array_index_range_remain_named_object_properties() {
    let initial = r#"{"name":"demo","config":{"mode":"keep"}}"#;
    let (_, stored) = compare(
        initial,
        &[
            "set",
            "config[0x100000000]=large",
            "config[0xFFFFFFFF]=limit",
            "config[0xFFFFFFFE]=index",
        ],
        false,
    );
    assert_eq!(
        stored,
        r#"{"name":"demo","config":{"4294967294":"index","mode":"keep","4294967296":"large","4294967295":"limit"}}"#
    );
    let (_, restored) = compare(
        &stored,
        &[
            "delete",
            "config[0xFFFFFFFE]",
            "config[0xFFFFFFFF]",
            "config[0x100000000]",
        ],
        false,
    );
    assert_eq!(restored, initial);
}

#[test]
fn numeric_projections_share_javascript_thresholds_and_binary64_rounding() {
    let original = r#"{"name":"root","tiny":0.000001,"smaller":0.0000001,"large":100000000000000000000,"rounded":9007199254740993,"list":[0.000001,9007199254740993],"config":{"rate":0.000001}}"#;
    for (args, expected) in [
        (&["get", "tiny"][..], "0.000001\n"),
        (
            &["get", "smaller", "rounded"],
            "smaller = 1e-7\nrounded = 9007199254740992\n",
        ),
        (&["get", "large"], "100000000000000000000\n"),
        (&["get", "list"], "[ 0.000001, 9007199254740992 ]\n"),
        (&["get", "config"], "{ rate: 0.000001 }\n"),
        (
            &["get", "--json", "tiny", "large", "rounded"],
            "{\n  \"tiny\": 0.000001,\n  \"large\": 100000000000000000000,\n  \"rounded\": 9007199254740992\n}\n",
        ),
    ] {
        let (output, stored) = compare(original, args, false);
        assert_eq!(output, expected, "{args:?}");
        assert_eq!(stored, original);
    }
}

#[test]
fn workspace_numeric_text_and_json_use_the_same_number_values() {
    let original =
        r#"{"name":"root","workspaces":["packages/*"],"val":[0.000001,9007199254740993]}"#;
    let members = &[("child", "member")];
    for (args, expected) in [
        (
            &["get", "--workspaces", "--include-workspace-root", "val"][..],
            "root 0.000001,9007199254740992\n",
        ),
        (
            &[
                "get",
                "--workspaces",
                "--include-workspace-root",
                "--json",
                "val",
            ],
            "{\n  \"root\": {\n    \"val\": [\n      0.000001,\n      9007199254740992\n    ]\n  },\n  \"member\": {}\n}\n",
        ),
    ] {
        let (stdout, stored) = invoke_with_members(original, &["pkg"], args, false, members);
        assert_eq!(stdout, expected);
        assert_eq!(stored, original);
    }
}

// Actual pinned npm 12.2.3 responses from all seven ordinary W23
// dependency-map order fixtures. The manifest and each observable file are
// compared as bytes, not as semantically equal JSON maps.
#[test]
fn dependency_map_order_matches_pinned_npm_writes() {
    use std::{collections::BTreeMap, path::Path};

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Entry {
        directory: bool,
        contents: Vec<u8>,
        mode: u32,
    }

    #[cfg(unix)]
    fn mode(meta: &fs::Metadata) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    }
    #[cfg(not(unix))]
    fn mode(_: &fs::Metadata) -> u32 {
        0
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, value: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(value)).unwrap();
    }
    #[cfg(not(unix))]
    fn set_mode(_: &Path, _: u32) {}

    fn snapshot(root: &Path, path: &Path, out: &mut BTreeMap<String, Entry>) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            assert!(meta.is_dir() || meta.is_file(), "{path:?}");
            let key = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            let directory = meta.is_dir();
            let contents = if directory {
                Vec::new()
            } else {
                fs::read(&path).unwrap()
            };
            out.insert(
                key,
                Entry {
                    directory,
                    contents,
                    mode: mode(&meta),
                },
            );
            if directory {
                snapshot(root, &path, out);
            }
        }
    }

    let fixture: Value =
        serde_json::from_str(include_str!("pkg-dependency-order-w23.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let id = case["name"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let home = tmp.path().join("home");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&home).unwrap();
        let mut expected = BTreeMap::new();
        for seed in case["initial"].as_array().unwrap() {
            let key = seed["path"].as_str().unwrap();
            let path = root.join(key);
            let directory = seed["type"] == "directory";
            let contents = if directory {
                fs::create_dir_all(&path).unwrap();
                Vec::new()
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                let data = seed["contents"].as_str().unwrap().as_bytes().to_vec();
                fs::write(&path, &data).unwrap();
                data
            };
            set_mode(&path, seed["mode"].as_u64().unwrap() as u32);
            expected.insert(
                key.to_owned(),
                Entry {
                    directory,
                    contents,
                    mode: mode(&fs::symlink_metadata(path).unwrap()),
                },
            );
        }
        let mut initial = BTreeMap::new();
        snapshot(&root, &root, &mut initial);
        assert_eq!(initial, expected, "{id} seed");
        let target = case["target"].as_str().unwrap();
        for step in case["steps"].as_array().unwrap() {
            let args: Vec<_> = step["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap())
                .collect();
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
            cmd.current_dir(&root).env_clear();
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
                    cmd.env(key, value);
                }
            }
            let out = cmd
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env("LC_ALL", "C.UTF-8")
                .env("TZ", "UTC")
                .env("TERM", "dumb")
                .env("NO_COLOR", "1")
                .env("npm_config_offline", "true")
                .env("npm_config_ignore_scripts", "true")
                .env("npm_config_audit", "false")
                .env("npm_config_fund", "false")
                .env("npm_config_update_notifier", "false")
                .env("npm_config_color", "false")
                .env("npm_config_userconfig", home.join("nonexistent-user.npmrc"))
                .env(
                    "npm_config_globalconfig",
                    home.join("nonexistent-global.npmrc"),
                )
                .env("npm_config_cache", home.join("cache"))
                .env("npm_config_prefix", home.join("prefix"))
                .args(&args)
                .output()
                .unwrap();
            assert_eq!(
                out.status.code(),
                Some(step["status"].as_i64().unwrap() as i32),
                "{id} {args:?}: {out:?}"
            );
            assert_eq!(
                out.stdout,
                step["stdout"].as_str().unwrap().as_bytes(),
                "{id} {args:?} stdout"
            );
            assert_eq!(
                out.stderr,
                step["stderr"].as_str().unwrap().as_bytes(),
                "{id} {args:?} stderr"
            );
            expected.get_mut(target).unwrap().contents =
                step["manifest"].as_str().unwrap().as_bytes().to_vec();
            let mut actual = BTreeMap::new();
            snapshot(&root, &root, &mut actual);
            assert_eq!(actual, expected, "{id} {args:?} files/modes");
        }
    }
}
