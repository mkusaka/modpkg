//! Translated from npm/cli test/lib/commands/query.js and its TAP snapshots.
//! The numbers are the upstream test sites. Cases share identical filesystem fixtures.
use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::LazyLock};

static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/query.json")).unwrap());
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
}

fn case(site: &str) {
    case_with_scope(site, None);
}

fn case_with_scope(site: &str, scope: Option<&[&str]>) {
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
    let args = test["args"]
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
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    if let Some(flags) = scope {
        command.args(flags);
        command.args(args.iter().filter(|arg| **arg != "--global"));
    } else {
        command.args(&args);
    }
    command
        .current_dir(&project)
        .env("HOME", &root)
        .env("USERPROFILE", &root)
        .env("npm_config_offline", "true");
    if is_global {
        command.arg("--prefix").arg(&global);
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

    assert_eq!(
        result.status.success(),
        test["error"].is_null() && test["warn"].is_null(),
        "{args:?}: {err} {stdout}"
    );
    if let Some(error) = test["error"].as_str() {
        assert!(err.contains(error), "{err}");
        return;
    }
    if let Some(warn) = test["warn"].as_str() {
        assert_eq!(err.trim(), format!("mod warn {warn}"));
        assert_eq!(result.status.code(), Some(1));
    }
    let mut actual: Vec<Value> = serde_json::from_str(&stdout).unwrap();
    for item in &mut actual {
        for field in ["path", "realpath"] {
            if let Some(raw) = item[field].as_str() {
                item[field] = normalize(raw).into();
            }
        }
    }
    match site {
        "199" => {
            assert_eq!(actual.len(), 1);
            assert_eq!(actual[0]["location"], "node_modules/nopt");
            assert!(actual[0]["realpath"].as_str().unwrap().contains(".store"));
        }
        "208" => {
            let find = |name: &str| {
                actual.iter().find(|n| n["name"] == name).unwrap()["location"]
                    .as_str()
                    .unwrap()
            };
            assert_eq!(find("nopt"), "node_modules/nopt");
            assert_eq!(
                find("abbrev"),
                "node_modules/.store/abbrev-hash/node_modules/abbrev"
            );
        }
        "493" => {
            let mut names: Vec<_> = actual.iter().map(|n| n["name"].as_str().unwrap()).collect();
            names.sort();
            assert_eq!(names, ["a", "b"]);
        }
        _ if test["count"].is_number() => {
            assert_eq!(actual.len(), test["count"].as_u64().unwrap() as usize)
        }
        _ => assert_eq!(Value::Array(actual), test["expected"]),
    }
}

#[test]
fn query_7_simple_query() {
    case("7");
}

#[test]
fn query_36_recursive_tree() {
    case("36");
}

#[test]
fn query_65_workspace_query() {
    case("65");
}

#[test]
fn query_102_include_workspace_root() {
    case("102");
}

#[test]
fn query_139_linked_node() {
    case("139");
}

#[test]
fn query_199_root_reports_the_logical_link_location() {
    case("199");
}

#[test]
fn query_208_root_keeps_direct_deps_logical_and_transitive_deps_canonical() {
    case("208");
}

#[test]
fn query_218_global() {
    case("218");
}

#[test]
fn query_240_no_package_lock() {
    case("240");
}

#[test]
fn query_257_with_package_lock() {
    case("257");
}

#[test]
fn query_295_with_package_lock_and_workspace() {
    case("295");
}

#[test]
fn query_339_no_package_lock_and_workspace() {
    case("339");
}

#[test]
fn query_363_missing_workspace_in_tree() {
    case("363");
}

#[test]
fn query_401_false_has_entries() {
    case("401");
}

#[test]
fn query_411_false_no_entries() {
    case("411");
}

#[test]
fn query_420_true_has_entries() {
    case("420");
}

#[test]
fn query_429_true_no_entries() {
    case("429");
}

#[test]
fn query_439_count_matches() {
    case("439");
}

#[test]
fn query_448_count_1_does_not_match() {
    case("448");
}

#[test]
fn query_458_count_3_does_not_match() {
    case("458");
}

#[test]
fn query_471_missing() {
    case("471");
}

#[test]
fn query_493_linked_strategy_surfaces_undeclared_workspaces() {
    case("493");
}

#[test]
fn force_actual_reports_the_url_without_copying_lock_integrity() {
    let tmp = tempfile::tempdir().unwrap();
    let url = "https://registry.invalid/a/-/a-1.0.0.tgz";
    seed(
        tmp.path(),
        &serde_json::json!({
            "package.json":{"name":"root","dependencies":{"a":"^1"}},
            "node_modules":{"a":{"package.json":{"name":"a","version":"1.0.0","funding":"https://example.invalid/"}}},
            "package-lock.json":{"lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"a":"^1"}},
                "node_modules/a":{"version":"1.0.0","resolved":url,"integrity":"sha512-dummy"}
            }}
        }),
    );
    for frozen in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args(["query", "#a"]).current_dir(tmp.path());
        if frozen {
            cmd.arg("--package-lock-only");
        }
        let result = cmd.output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let actual: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(actual[0]["resolved"], url);
        if frozen {
            assert_eq!(actual[0]["integrity"], "sha512-dummy");
        } else {
            assert!(actual[0].get("integrity").is_none());
            assert_eq!(actual[0]["funding"]["url"], "https://example.invalid/");
        }
    }
}

#[test]
fn query_scope_switches_preserve_pinned_global_and_local_results() {
    for scope in [
        &["--global", "true"][..],
        &["--no-global", "false"],
        &["--local=false"],
        &["-L", "global"],
    ] {
        case_with_scope("218", Some(scope));
    }
    for scope in [
        &["--global", "false"][..],
        &["--global", "--local"],
        &["--location", "project"],
    ] {
        case_with_scope("139", Some(scope));
    }
}
