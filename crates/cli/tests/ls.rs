//! Translated from npm/cli test/lib/commands/ls.js and its TAP snapshots.
//! The numbers are the upstream test sites. Cases share identical filesystem fixtures.
use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::LazyLock};

static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/ls.json")).unwrap());
fn seed(root: &Path, files: &Value) {
    fs::create_dir_all(root).unwrap();
    for (key, value) in files.as_object().unwrap() {
        let path = root.join(key);
        if let Some(target) = value["symlink"].as_str() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, &path).unwrap();
            #[cfg(windows)]
            {
                // Use native separators before passing the relative target to
                // CreateSymbolicLinkW. Some targets are created later in seed().
                std::os::windows::fs::symlink_dir(target.replace('/', "\\"), &path).unwrap();
            }
        } else if let Some(text) = value.as_str() {
            fs::write(path, text).unwrap();
        } else if key.ends_with(".json") {
            fs::write(path, value.to_string()).unwrap();
        } else {
            seed(&path, value);
        }
    }
    let lock = root.join(".package-lock.json");
    if lock.is_file() {
        fs::File::options()
            .write(true)
            .open(lock)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(10))
            .unwrap();
    }
}

// npm/cli 7acc3775 test/lib/commands/ls.js "with missing filter arg".
// nopt leaves a lone dash among positional arguments.
#[test]
fn lone_dash_is_a_list_filter() {
    let tmp = tempfile::tempdir().unwrap();
    seed(
        tmp.path(),
        &serde_json::json!({"package.json": {"name": "root", "version": "1.0.0"}}),
    );
    let list = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["ls", "--json"])
            .args(args)
            .output()
            .unwrap()
    };
    let explicit = list(&["--", "-"]);
    let actual = list(&["-"]);
    assert_eq!(actual.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&actual.stdout).unwrap();
    assert_eq!(report["name"], "root");
    assert_eq!(actual.stdout, explicit.stdout);
    assert_eq!(actual.stderr, explicit.stderr);
}

fn matches_subset(actual: &Value, expected: &Value) {
    if let Some(obj) = expected.as_object() {
        for (key, val) in obj {
            matches_subset(&actual[key], val);
        }
    } else {
        assert_eq!(actual, expected);
    }
}

fn case(site: &str) {
    case_with_flags(site, &[]);
}

fn case_with_flags(site: &str, flags: &[&str]) {
    let test = &DATA["cases"][site];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("prefix");
    let global = root.join("global");
    let lib = if cfg!(windows) {
        global.clone()
    } else {
        global.join("lib")
    };
    let mut args = test["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect::<Vec<_>>();
    let is_global = args.contains(&"--global");
    fs::create_dir(&project).unwrap();
    seed(
        if is_global { &lib } else { &project },
        &DATA["fixtures"][test["fixture"].as_str().unwrap()],
    );
    // npm/cli ls.js:686,2098,3354 inject the array into the mock config.
    // The nopt CLI instead discards --omit=prod as an invalid option value.
    if args.contains(&"--omit=prod") {
        let mut config = String::new();
        args.retain(|arg| {
            if let Some(kind) = arg.strip_prefix("--omit=") {
                config.push_str(&format!("omit[]={kind}\n"));
                false
            } else {
                true
            }
        });
        fs::write(project.join(".npmrc"), config).unwrap();
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(&project)
        .args(&args)
        .args(flags)
        .env("HOME", &root)
        .env("USERPROFILE", &root)
        .env("npm_config_offline", "true");
    if is_global {
        command.arg("--prefix").arg(&global);
    }
    if args[0] == "completion" {
        command
            .env_remove("NPM_CONFIG_PREFIX")
            .env("npm_config_prefix", &global)
            .env_remove("PREFIX")
            .env("COMP_CWORD", "2");
    }
    let result = command.output().unwrap();
    let normalize = |s: &str| {
        s.replace('\\', "/")
            .replace("//?/", "")
            .replace(
                &lib.display()
                    .to_string()
                    .replace('\\', "/")
                    .replace("//?/", ""),
                "{CWD}/global",
            )
            .replace(
                &root
                    .display()
                    .to_string()
                    .replace('\\', "/")
                    .replace("//?/", ""),
                "{CWD}",
            )
    };
    let err = normalize(&String::from_utf8(result.stderr).unwrap());
    let stdout = String::from_utf8(result.stdout).unwrap();
    // npm/cli ls.js:1990 snapshots empty parseable output. The null
    // parseable visitor skips the unmatched-root exit-code branch.
    let unmatched = test["no_match"] == true;
    let paths_only = args.contains(&"--parseable") && !args.contains(&"--json");
    if unmatched {
        assert_eq!(result.status.code(), Some(i32::from(!paths_only)));
        assert!(err.is_empty(), "{args:?}: {err}");
        if paths_only {
            assert_eq!(stdout, "\n");
        }
    }
    assert_eq!(
        result.status.success(),
        test["error"].is_null() && (!unmatched || paths_only),
        "{args:?}: {err} {stdout}"
    );
    for field in ["error", "message"] {
        if let Some(s) = test[field].as_str() {
            // The upstream fixture stores the message before npm's logger
            // adds its prefix to each line of a multiline diagnostic.
            let logged = s.replace('\n', "\nmod error ");
            assert!(err.contains(&logged), "{s} missing from {err}");
        }
    }
    if args.contains(&"--json") {
        let mut actual: Value = serde_json::from_str(&stdout).unwrap();
        fn paths(value: &mut Value, normalize: &impl Fn(&str) -> String) {
            match value {
                Value::Object(m) => m.values_mut().for_each(|v| paths(v, normalize)),
                Value::Array(a) => a.iter_mut().for_each(|v| paths(v, normalize)),
                Value::String(s) => *s = normalize(s),
                _ => {}
            }
        }
        paths(&mut actual, &normalize);
        if test["subset"].is_object() {
            matches_subset(&actual, &test["subset"]);
        } else {
            let mut expected = test["expected"].clone();
            if is_global {
                expected["name"] = lib.file_name().unwrap().to_str().unwrap().into();
            }
            assert_eq!(actual, expected);
        }
    } else {
        let text = normalize(stdout.trim_end_matches(['\n', '\r']));
        if let Some(expected) = test["expected"].as_str() {
            assert_eq!(text, expected);
        }
        for (field, present) in [("contains", true), ("excludes", false)] {
            for value in test[field].as_array().into_iter().flatten() {
                assert_eq!(
                    text.contains(value.as_str().unwrap()),
                    present,
                    "{value} in {text}"
                );
            }
        }
    }
}

#[test]
fn ls_132_no_args() {
    case("132");
}

#[test]
fn ls_132_trailing_log_shorthands_preserve_the_tree() {
    for flag in ["-d", "--d", "--dd", "--ddd", "--verbose"] {
        case_with_flags("132", &[flag]);
    }
}

#[test]
fn ls_154_missing_package_json() {
    case("154");
}

#[test]
fn ls_168_workspace_and_missing_optional_dep() {
    case("168");
}

#[test]
fn ls_208_extraneous_deps() {
    case("208");
}

#[test]
fn ls_226_overridden_dep() {
    case("226");
}

#[test]
fn ls_269_overridden_dep_w_color() {
    case("269");
}

#[test]
fn ls_336_packageextensions_dep() {
    case("336");
}

#[test]
fn ls_343_packageextensions_dep_json() {
    case("343");
}

#[test]
fn ls_378_npm_extension_dep() {
    case("378");
}

#[test]
fn ls_385_npm_extension_dep_json() {
    case("385");
}

#[test]
fn ls_397_with_filter_arg() {
    case("397");
}

#[test]
fn ls_422_with_dot_filter_arg() {
    case("422");
}

#[test]
fn ls_448_with_filter_arg_nested_dep() {
    case("448");
}

#[test]
fn ls_470_with_multiple_filter_args() {
    case("470");
}

#[test]
fn ls_501_with_missing_filter_arg() {
    case("501");
}

#[test]
fn ls_544_depth_0() {
    case("544");
}

#[test]
fn ls_632_missing_invalid_extraneous() {
    case("632");
}

#[test]
fn ls_664_colored_output() {
    case("664");
}

#[test]
fn ls_686_dev() {
    case("686");
}

#[test]
fn ls_716_link() {
    case("716");
}

#[test]
fn ls_757_print_deduped_symlinks() {
    case("757");
}

#[test]
fn ls_793_production() {
    case("793");
}

#[test]
fn ls_821_long() {
    case("821");
}

#[test]
fn ls_852_long_depth_0() {
    case("852");
}

#[test]
fn ls_888_json_read_problems() {
    case("888");
}

#[test]
fn ls_899_empty_location() {
    case("899");
}

#[test]
fn ls_905_invalid_peer_dep() {
    case("905");
}

#[test]
fn ls_936_invalid_deduped_dep() {
    case("936");
}

#[test]
fn ls_977_deduped_missing_dep() {
    case("977");
}

#[test]
fn ls_1013_unmet_peer_dep() {
    case("1013");
}

#[test]
fn ls_1109_cycle_deps_with_filter_args() {
    case("1109");
}

#[test]
fn ls_1147_with_no_args_dedupe_entries() {
    case("1147");
}

#[test]
fn ls_1194_with_no_args_dedupe_entries_and_not_displaying_all() {
    case("1194");
}

#[test]
fn ls_1245_with_args_and_dedupe_entries() {
    case("1245");
}

#[test]
fn ls_1293_with_args_and_different_order_of_items() {
    case("1293");
}

#[test]
fn ls_1340_using_aliases() {
    case("1340");
}

#[test]
fn ls_1384_resolved_points_to_git_ref() {
    case("1384");
}

#[test]
fn ls_1431_broken_resolved_field() {
    case("1431");
}

#[test]
fn ls_1475_from_and_resolved_properties() {
    case("1475");
}

#[test]
fn ls_1527_global() {
    case("1527");
}

#[test]
fn ls_1564_filtering_by_child_of_missing_dep() {
    case("1564");
}

#[test]
fn ls_1711_should_list_workspaces_properly_with_default_configs() {
    case("1711");
}

#[test]
fn ls_1716_should_not_list_workspaces_with_no_workspaces() {
    case("1716");
}

#[test]
fn ls_1723_should_list_all_workspaces_properly() {
    case("1723");
}

#[test]
fn ls_1726_should_list_only_prod_deps_of_workspaces() {
    case("1726");
}

#[test]
fn ls_1731_should_filter_single_workspace() {
    case("1731");
}

#[test]
fn ls_1734_should_filter_using_workspace_config() {
    case("1734");
}

#[test]
fn ls_1739_should_include_root_and_specified_workspace() {
    case("1739");
}

#[test]
fn ls_1745_should_filter_by_parent_folder_workspace_config() {
    case("1745");
}

#[test]
fn ls_1750_should_print_all_tree_and_filter_by_dep_within_only_the_ws_subtree() {
    case("1750");
}

#[test]
fn ls_1812_should_list_a_in_top_level_only() {
    case("1812");
}

#[test]
fn ls_1814_should_print_empty_results_msg() {
    case("1814");
}

#[test]
fn ls_1817_should_print_expected_result() {
    case("1817");
}

#[test]
fn ls_1823_no_args() {
    case("1823");
}

#[test]
fn ls_1845_missing_package_json() {
    case("1845");
}

#[test]
fn ls_1859_extraneous_deps() {
    case("1859");
}

#[test]
fn ls_1877_overridden_dep() {
    case("1877");
}

#[test]
fn ls_1915_with_filter_arg() {
    case("1915");
}

#[test]
fn ls_1937_with_filter_arg_nested_dep() {
    case("1937");
}

#[test]
fn ls_1959_with_multiple_filter_args() {
    case("1959");
}

#[test]
fn ls_1990_with_missing_filter_arg() {
    case("1990");
}

#[test]
fn ls_2012_default_depth_value_should_be_0() {
    case("2012");
}

#[test]
fn ls_2034_depth_0() {
    case("2034");
}

#[test]
fn ls_2054_depth_1() {
    case("2054");
}

#[test]
fn ls_2076_missing_invalid_extraneous() {
    case("2076");
}

#[test]
fn ls_2098_dev() {
    case("2098");
}

#[test]
fn ls_2129_link() {
    case("2129");
}

#[test]
fn ls_2170_production() {
    case("2170");
}

#[test]
fn ls_2201_long() {
    case("2201");
}

#[test]
fn ls_2232_long_with_extraneous_deps() {
    case("2232");
}

#[test]
fn ls_2253_long_missing_invalid_extraneous() {
    case("2253");
}

#[test]
fn ls_2278_long_print_symlink_target_location() {
    case("2278");
}

#[test]
fn ls_2319_long_depth_0() {
    case("2319");
}

#[test]
fn ls_2355_json_read_problems() {
    case("2355");
}

#[test]
fn ls_2368_empty_location() {
    case("2368");
}

#[test]
fn ls_2378_unmet_peer_dep() {
    case("2378");
}

#[test]
fn ls_2411_unmet_optional_dep() {
    case("2411");
}

#[test]
fn ls_2449_cycle_deps() {
    case("2449");
}

#[test]
fn ls_2488_using_aliases() {
    case("2488");
}

#[test]
fn ls_2530_resolved_points_to_git_ref() {
    case("2530");
}

#[test]
fn ls_2578_from_and_resolved_properties() {
    case("2578");
}

#[test]
fn ls_2632_global() {
    case("2632");
}

#[test]
fn ls_2738_json() {
    case("2738");
}

#[test]
fn ls_2743_parseable() {
    case("2743");
}

#[test]
fn ls_2748_human_output() {
    case("2748");
}

#[test]
fn ls_2756_no_args() {
    case("2756");
}

#[test]
fn ls_2800_missing_package_json() {
    case("2800");
}

#[test]
fn ls_2854_extraneous_deps() {
    case("2854");
}

#[test]
fn ls_2904_overridden_dep() {
    case("2904");
}

#[test]
fn ls_2959_missing_deps_long() {
    case("2959");
}

#[test]
fn ls_3000_with_filter_arg() {
    case("3000");
}

#[test]
fn ls_3035_with_filter_arg_nested_dep() {
    case("3035");
}

#[test]
fn ls_3076_with_multiple_filter_args() {
    case("3076");
}

#[test]
fn ls_3129_with_missing_filter_arg() {
    case("3129");
}

#[test]
fn ls_3158_default_depth_value_should_now_be_0() {
    case("3158");
}

#[test]
fn ls_3197_depth_0() {
    case("3197");
}

#[test]
fn ls_3237_depth_1() {
    case("3237");
}

#[test]
fn ls_3283_missing_invalid_extraneous() {
    case("3283");
}

#[test]
fn ls_3354_dev() {
    case("3354");
}

#[test]
fn ls_3410_link() {
    case("3410");
}

#[test]
fn ls_3465_production() {
    case("3465");
}

#[test]
fn ls_3523_from_lockfile() {
    case("3523");
}

#[test]
fn ls_3661_long() {
    case("3661");
}

#[test]
fn ls_3807_long_depth_0() {
    case("3807");
}

#[test]
fn ls_3915_json_read_problems() {
    case("3915");
}

#[test]
fn ls_3949_empty_location() {
    case("3949");
}

#[test]
fn ls_3955_unmet_peer_dep() {
    case("3955");
}

#[test]
fn ls_4044_unmet_optional_dep() {
    case("4044");
}

#[test]
fn ls_4140_cycle_deps() {
    case("4140");
}

#[test]
fn ls_4203_using_aliases() {
    case("4203");
}

#[test]
fn ls_4258_resolved_points_to_git_ref() {
    case("4258");
}

#[test]
fn ls_4322_from_and_resolved_properties() {
    case("4322");
}

#[test]
fn ls_4404_node_name_fallback_if_missing_root_package_name() {
    case("4404");
}

#[test]
fn ls_4426_global() {
    case("4426");
}

#[test]
fn ls_4485_show_multiple_invalid_reasons() {
    case("4485");
}

#[test]
fn ls_4539_no_args() {
    case("4539");
}

#[test]
fn ls_4599_extraneous_deps() {
    case("4599");
}

#[test]
fn ls_4654_missing_deps_long() {
    case("4654");
}

#[test]
fn ls_4704_with_filter_arg() {
    case("4704");
}

#[test]
fn ls_4758_with_filter_arg_nested_dep() {
    case("4758");
}

#[test]
fn ls_4817_with_multiple_filter_args() {
    case("4817");
}

#[test]
fn ls_4881_with_missing_filter_arg() {
    case("4881");
}

#[test]
fn ls_4926_default_depth_value_should_now_be_0() {
    case("4926");
}

#[test]
fn ls_4981_depth_0() {
    case("4981");
}

#[test]
fn ls_5037_depth_1() {
    case("5037");
}

#[test]
fn ls_5099_missing_invalid_extraneous() {
    case("5099");
}

#[test]
fn ls_5176_from_lockfile() {
    case("5176");
}

#[test]
fn ls_5285_using_aliases() {
    case("5285");
}

#[test]
fn ls_5327_resolved_points_to_git_ref() {
    case("5327");
}

#[test]
fn ls_5375_completion() {
    case("5375");
}

#[test]
fn ls_5392_should_not_report_undeclared_workspaces_as_unmet_dependency() {
    case("5392");
}

#[test]
fn ls_5431_should_not_report_devdeps_of_store_packages_as_unmet_dependency() {
    case("5431");
}

#[test]
fn ls_5466_should_not_report_devdeps_of_linked_transitive_packages_as_unmet_dependency() {
    case("5466");
}

#[test]
fn ls_5497_should_still_report_declared_workspace_as_unmet_dependency_when_missing() {
    case("5497");
}

#[test]
fn ls_5556_human_output_annotates_the_patched_dependency() {
    case("5556");
}

#[test]
fn ls_5563_json_output_records_the_patch_path() {
    case("5563");
}

#[test]
fn global_scope_is_resolved_before_applying_a_list_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("store");
    fs::create_dir_all(root.join("lib")).unwrap();
    let list = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .arg("--prefix")
            .arg(&root)
            .args(args)
            .arg("--parseable")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        output.stdout
    };
    let local = list(&["ls"]);
    let global = list(&["ls", "--global"]);
    if !cfg!(windows) {
        assert_ne!(local, global);
    }
    assert_eq!(list(&["--global", "true", "list"]), global);
    assert_eq!(list(&["ls", "--global=true"]), global);
    assert_eq!(list(&["--local", "false", "ls"]), global);
    assert_eq!(list(&["-L", "global", "ls", "--no-global"]), global);
    assert_eq!(list(&["--global", "false", "ls"]), local);
    assert_eq!(list(&["ls", "--global", "--local"]), local);
    assert_eq!(list(&["ls", "-g=false"]), local);
}

#[test]
fn install_links_validates_physical_directories_and_workspace_links() {
    use serde_json::json;
    for (linked, workspace) in [(false, false), (true, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let mut root = json!({
            "name":"app",
            "version":"1.0.0",
            "dependencies":{"demo":"file:vendor"}
        });
        if workspace {
            root["workspaces"] = json!(["vendor"]);
        }
        let pkg = json!({"name":"demo","version":"1.0.0"});
        let installed = if linked {
            json!({"symlink":"../vendor"})
        } else {
            json!({"package.json":pkg})
        };
        seed(
            dir.path(),
            &json!({
                "package.json":root,
                "vendor":{"package.json":pkg},
                "node_modules":{"demo":installed}
            }),
        );
        for (args, valid) in [
            (&["ls"][..], linked),
            (&["ls", "--no-install-links"], linked),
            (&["--install-links", "false", "list"], linked),
            (&["ls", "--install-links"], !linked || workspace),
            (&["ll", "--install-links=true"], !linked || workspace),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(dir.path())
                .env("HOME", dir.path())
                .env("USERPROFILE", dir.path())
                .env_remove("npm_config_install_links")
                .args(args)
                .arg("--parseable")
                .output()
                .unwrap();
            assert_eq!(out.status.success(), valid, "{args:?} {out:?}");
            if !valid {
                assert!(String::from_utf8_lossy(&out.stderr).contains("ELSPROBLEMS"));
            }
        }
    }
}

#[test]
fn global_list_ignores_a_project_manifest_at_the_installation_root() {
    let temp = tempfile::tempdir().unwrap();
    // Exercise a non-link root even when macOS maps /var to /private/var.
    let prefix = if cfg!(unix) {
        temp.path().canonicalize().unwrap().join("global")
    } else {
        temp.path().join("global")
    };
    let root = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    seed(
        &root,
        &serde_json::json!({
            "package.json":{"name":"ignored","version":"9.9.9","dependencies":{"absent":"*"}},
            "node_modules":{"demo":{"package.json":{"name":"demo","version":"1.0.0"}}}
        }),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(temp.path())
        .env("HOME", temp.path())
        .env("USERPROFILE", temp.path())
        .arg("--prefix")
        .arg(&prefix)
        .args(["ls", "--global", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["name"], if cfg!(windows) { "global" } else { "lib" });
    assert!(report.get("version").is_none());
    assert_eq!(report["dependencies"]["demo"]["version"], "1.0.0");
    assert!(report["dependencies"].get("absent").is_none());
}

// npm/cli test/lib/base-cmd.js "validateCli errors on unknown file configs
// when strict-npmrc is set". Validation precedes tree and selector errors.
#[test]
fn inspection_commands_validate_config_before_reading_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), r#"{"name":"demo"}"#).unwrap();
    let config = root.join("user.conf");
    fs::write(&config, "unknown-cli-demo=nonpublic-value\n").unwrap();
    for cmd in ["ls", "ll", "explain", "query"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([cmd, "--json", "--strict-npmrc", "true", "--userconfig"])
            .arg(&config)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{cmd}: {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "EUNKNOWNCONFIG", "{cmd}: {out:?}");
        assert!(report.to_string().contains("unknown-cli-demo"));
        assert!(!report.to_string().contains("nonpublic-value"));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("nonpublic-value"));
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ls", "--strict-npmrc", "--no-strict-npmrc", "--userconfig"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warnings = String::from_utf8_lossy(&out.stderr);
    assert_eq!(warnings.matches("unknown-cli-demo").count(), 1);
    assert!(!warnings.contains("nonpublic-value"));
}

// npm/cli 7acc3775 lib/commands/ls.js and lib/utils/format.js format the
// serialized long listing. U+0001 is escaped by JSON before terminal display.
#[test]
fn long_tree_json_renders_description_controls_after_serialization() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({
        "name":"app", "version":"1.0.0", "description":"a\u{7f}b\u{85}tail\u{1}"
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ls", "--offline", "--long", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["description"], "a^?b^Etail\u{1}");
}

fn ls_long_text(root: &Path, mode: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ls", "--offline", "--long", "--no-color", mode])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

// npm/cli 7acc3775 lib/commands/ls.js parseableOutput trims the final
// block. The human tree retains internal whitespace before format.js.
#[test]
fn listing_escapes_metadata_and_trims_only_the_parseable_tail() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = serde_json::json!({
        "name":"a\u{7f}b\u{85}tail", "version":"1.2.3   ", "description":"first\r\nnext\u{1}"
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let paths = ls_long_text(root, "--parseable");
    assert!(paths.ends_with(":a^?b^Etail@1.2.3\n"), "{paths:?}");
    let tree = ls_long_text(root, "--no-parseable");
    assert!(tree.starts_with("a^?b^Etail@1.2.3   \n"), "{tree:?}");
    assert!(tree.contains("first\n"), "{tree:?}");
    assert!(tree.contains("next^A\n"), "{tree:?}");
}

// npm/cli 7acc3775 lib/commands/ls.js getJsonOutputItem and Arborist
// lib/node.js get version. The long projection copies packageInfo last.
#[test]
fn ls_version_projection_keeps_truthy_values_and_long_manifest_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/empty");
    fs::create_dir_all(&dep).unwrap();
    let manifest = r#"{"name":"empty","version":""}"#;
    fs::write(dep.join("package.json"), manifest).unwrap();
    let run = |version: Value, mode| {
        let pkg = serde_json::json!({
            "name":"app", "version":version, "dependencies":{"empty":"*"}
        });
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["ls", "--offline", "--json", mode])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let short = run("".into(), "--no-long");
    assert!(short.get("version").is_none());
    assert!(short["dependencies"]["empty"].get("version").is_none());
    let long = run("".into(), "--long");
    assert_eq!(long["version"], "");
    assert_eq!(long["dependencies"]["empty"]["version"], "");
    let numeric = run(42.into(), "--no-long");
    assert_eq!(numeric["version"], 42);
}

// npm/cli 7acc3775 lib/commands/ls.js human and parseable views both
// use Arborist Node.pkgid, which interpolates the raw manifest version.
#[test]
fn ls_text_uses_raw_package_versions_for_root_and_installed_nodes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/empty");
    fs::create_dir_all(&dep).unwrap();
    let manifest = r#"{"name":"empty","version":false}"#;
    fs::write(dep.join("package.json"), manifest).unwrap();
    let pkg = serde_json::json!({"name":"app","version":42,"dependencies":{"empty":"*"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let paths = ls_long_text(root, "--parseable");
    assert!(paths.contains(":app@42\n"), "{paths:?}");
    assert!(paths.ends_with(":empty@false\n"), "{paths:?}");
    let tree = ls_long_text(root, "--no-parseable");
    assert!(tree.starts_with("app@42\n"), "{tree:?}");
    assert!(tree.contains("empty@false\n"), "{tree:?}");
}

// npm/cli 7acc3775 lib/commands/ls.js interpolates description || '' in
// the human tree. getJsonOutputItem keeps the original manifest values.
#[test]
fn long_tree_interpolates_non_string_descriptions_only_for_text() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/dep");
    fs::create_dir_all(&dep).unwrap();
    let pkg = r#"{"name":"root","description":123,"dependencies":{"dep":"*"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let child = r#"{"name":"dep","version":"1.0.0","description":["a","b"]}"#;
    fs::write(dep.join("package.json"), child).unwrap();
    let tree = ls_long_text(root, "--no-parseable");
    assert!(tree.contains(" 123\n"), "{tree:?}");
    assert!(tree.contains("    a,b\n"), "{tree:?}");
    let json: serde_json::Value = serde_json::from_str(&ls_long_text(root, "--json")).unwrap();
    assert_eq!(json["description"], 123);
    let description = &json["dependencies"]["dep"]["description"];
    assert_eq!(description, &serde_json::json!(["a", "b"]));
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js and ls.js depth
// cases. BOM trims away before validation, NEXT LINE remains invalid.
#[test]
fn inspection_options_use_javascript_whitespace_for_lists_and_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"app","dependencies":{"a":"*"},"devDependencies":{"c":"*"}}"#;
    fs::write(root.join("package.json"), pkg).unwrap();
    for name in ["a", "b", "c"] {
        let path = root.join("node_modules").join(name);
        fs::create_dir_all(&path).unwrap();
        let mut pkg = serde_json::json!({"name":name,"version":"1.0.0"});
        if name == "a" {
            pkg["dependencies"] = serde_json::json!({"b":"*"});
        }
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    for (space, valid) in [('\u{feff}', true), ('\u{85}', false)] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env_remove("NODE_ENV")
            .args(["ls", "--offline", "--json"])
            .arg(format!("--omit={space}dev{space}"))
            .arg(format!("--depth={space}1{space}"))
            .arg(format!("--fetch-retries={space}2{space}"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        let deps = &data["dependencies"];
        assert_eq!(deps["a"]["dependencies"]["b"].is_object(), valid);
        assert_eq!(deps.get("c").is_none(), valid);
        let stderr = String::from_utf8(out.stderr).unwrap();
        for key in ["omit", "depth", "fetch-retries"] {
            let warning = format!("invalid config {key}=");
            assert_eq!(stderr.contains(&warning), !valid, "{stderr}");
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/ls.js:4404 "node.name fallback if
// missing root package name" and getJsonOutputItem's truthiness check.
#[test]
fn short_json_preserves_truthy_root_names_before_the_folder_fallback() {
    use serde_json::json;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    fs::create_dir(&root).unwrap();
    for (name, expected) in [
        (json!(42), json!(42)),
        (json!(true), json!(true)),
        (json!([]), json!([])),
        (json!({}), json!({})),
        (json!(false), json!("project")),
        (json!(0), json!("project")),
    ] {
        let pkg = json!({"name":name,"version":"1.0.0"});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(&root)
            .args(["ls", "--json", "--no-long", "--offline"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["name"], expected, "{pkg}");
    }
}

// npm/cli 7acc3775 test/lib/commands/ls.js "--long", "should output
// long json info". Extend _dependencies coverage to indexed properties.
#[test]
fn long_json_spreads_indexed_optional_dependencies_into_the_summary() {
    use serde_json::json;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (optional, summary) in [
        (json!(["foo", "bar@^2"]), json!({"0":"foo","1":"bar@^2"})),
        (json!("ab"), json!({"0":"a","1":"b"})),
    ] {
        let pkg = json!({"name":"app","optionalDependencies":optional});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["ls", "--json", "--long", "--offline"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["_dependencies"], summary);
        assert_eq!(data["optionalDependencies"], optional);
    }
}

// npm/cli 7acc3775 workspaces/config/test/index.js, "load configs from
// all files, cli, and env". Exercise the shared inspection flag parser.
#[test]
fn inspection_warnings_use_the_configured_stderr_color() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    let prefix = "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94minvalid config\x1b[39m";
    for command in ["ls", "prefix", "root"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args([command, "--depth=bad", "--color=always"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{command}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(&format!("{prefix} depth=")), "{err}");
        assert!(err.contains(&format!("{prefix} Must be ")), "{err}");
    }
}
