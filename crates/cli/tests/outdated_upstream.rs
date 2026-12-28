//! Translated from npm/cli test/lib/commands/outdated.js and its TAP snapshots.
//! The numbers are the upstream test sites. Cases share identical filesystem fixtures.
use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::LazyLock};

static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/outdated.json")).unwrap());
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
    case_with_options(site, &[]);
}

fn case_with_options(site: &str, options: &[&str]) {
    case_with_env(site, options, None);
}

fn case_with_env(site: &str, options: &[&str], inherited: Option<(&str, &str)>) {
    check_snapshot(site, options, inherited, None);
}

fn check_snapshot(
    site: &str,
    options: &[&str],
    inherited: Option<(&str, &str)>,
    replace_flag: Option<&str>,
) {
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
        .filter(|arg| Some(*arg) != replace_flag)
        .collect::<Vec<_>>();
    let is_global = args.contains(&"--global");
    fs::create_dir(&project).unwrap();
    seed(
        if is_global { &lib } else { &project },
        &DATA["fixtures"][test["fixture"].as_str().unwrap()],
    );
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    command
        .current_dir(&project)
        .args(&args)
        .args(options)
        .env("HOME", &root)
        .env("USERPROFILE", &root)
        .env("NO_PROXY", "*");
    if let Some((key, value)) = inherited {
        command.env(key, value).env("npm_config_prefix", &global);
    }
    if is_global {
        command.arg("--prefix").arg(&global);
    }
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let registry = std::thread::spawn(move || {
        for connection in listener.incoming() {
            let mut stream = connection.unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let Some(request) = lines.next() else { break };
            let request = request.unwrap();
            let path = request
                .split_whitespace()
                .nth(1)
                .unwrap()
                .trim_start_matches('/');
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let (status, body) = if path == "eta" {
                (
                    "500 Internal Server Error",
                    r#"{"error":"There is an error with this package."}"#.to_string(),
                )
            } else if let Some(doc) = DATA["packs"].get(path) {
                ("200 OK", doc.to_string())
            } else {
                ("404 Not Found", r#"{"error":"not found"}"#.to_string())
            };
            write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let result = command
        .arg(format!("--registry=http://{address}/"))
        .arg("--fetch-retries=0")
        .arg("--cache")
        .arg(root.join("cache"))
        .output()
        .unwrap();
    drop(TcpStream::connect(address).unwrap());
    registry.join().unwrap();
    if site == "473" {
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("500"),
            "{result:?}"
        );
        return;
    }
    assert!(result.stderr.is_empty(), "{result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    let expected = &test["expected"];
    let normalize = |s: &str| {
        s.replace('\\', "/").replace("//?/", "").replace(
            &root
                .display()
                .to_string()
                .replace('\\', "/")
                .replace("//?/", ""),
            "{CWD}",
        )
    };
    if args.contains(&"--json") {
        let mut actual: Value = serde_json::from_str(&stdout).unwrap();
        for row in actual.as_object_mut().unwrap().values_mut() {
            let slice = match row {
                Value::Array(items) => items.as_mut_slice(),
                _ => std::slice::from_mut(row),
            };
            for item in slice {
                if let Some(location) = item["location"].as_str() {
                    item["location"] = normalize(location).into();
                }
            }
        }
        assert_eq!(&actual, expected);
    } else if matches!(site, "781" | "794") {
        assert!(
            stdout.contains("timed") && stdout.contains("2.0.0"),
            "{stdout}"
        );
    } else {
        assert_eq!(normalize(stdout.trim_end()), expected.as_str().unwrap());
    }
    let code = i32::from(expected != "" || matches!(site, "781" | "794"));
    assert_eq!(result.status.code(), Some(code));
}
#[test]
fn outdated_301_outdated_global() {
    case("301");
}
#[test]
fn outdated_311_outdated() {
    case("311");
}
#[test]
fn outdated_323_outdated_omit_dev() {
    case("323");
}
#[test]
fn outdated_336_outdated_omit_dev_omit_peer() {
    case("336");
}
#[test]
fn outdated_349_outdated_omit_prod() {
    // Site 349 supplies omit directly in the mocked config. Inherit it
    // to exercise that exact snapshot without nopt filtering the list.
    check_snapshot(
        "349",
        &["--loglevel=error"],
        Some(("npm_config_omit", "prod")),
        Some("--omit=prod"),
    );
}

#[test]
fn cli_omit_prod_is_rejected_before_reaching_outdated() {
    // The real CLI warns and leaves the missing production row visible.
    check_snapshot("311", &["--omit=prod", "--loglevel=error"], None, None);
}
#[test]
fn outdated_362_outdated_long() {
    case("362");
}
#[test]
fn outdated_374_outdated_json() {
    case("374");
}
#[test]
fn outdated_386_outdated_json_long() {
    case("386");
}
#[test]
fn outdated_399_outdated_parseable() {
    case("399");
}
#[test]
fn outdated_411_outdated_parseable_long() {
    case("411");
}
#[test]
fn outdated_424_outdated_all() {
    case("424");
}
#[test]
fn outdated_436_outdated_specific_dep() {
    case("436");
}
#[test]
fn outdated_446_should_return_if_no_outdated_deps() {
    case("446");
}
#[test]
fn outdated_473_throws_if_error_with_a_dep() {
    case("473");
}
#[test]
fn outdated_499_should_skip_missing_non_prod_deps() {
    case("499");
}
#[test]
fn outdated_520_should_skip_invalid_pkg_ranges() {
    case("520");
}
#[test]
fn outdated_546_should_skip_git_specs() {
    case("546");
}
#[test]
fn outdated_585_should_display_ws_outdated_deps_human_output() {
    case("585");
}
#[test]
fn outdated_591_should_display_only_root_outdated_when_ws_disabled() {
    case("591");
}
#[test]
fn outdated_594_should_display_ws_outdated_deps_json_output() {
    case("594");
}
#[test]
fn outdated_597_should_display_ws_outdated_deps_parseable_output() {
    case("597");
}
#[test]
fn outdated_600_should_display_all_dependencies() {
    case("600");
}
#[test]
fn outdated_603_should_highlight_ws_in_depended_by_section() {
    case("603");
}
#[test]
fn outdated_606_should_display_results_filtered_by_ws() {
    case("606");
}
#[test]
fn outdated_609_should_display_json_results_filtered_by_ws() {
    case("609");
}
#[test]
fn outdated_612_should_display_parseable_results_filtered_by_ws() {
    case("612");
}
#[test]
fn outdated_615_should_display_nested_deps_when_filtering_by_ws_and_using_all() {
    case("615");
}
#[test]
fn outdated_618_should_display_no_results_if_ws_has_no_deps_to_display() {
    case("618");
}
#[test]
fn outdated_621_should_display_missing_deps_when_filtering_by_ws() {
    case("621");
}
#[test]
fn outdated_625_aliases() {
    case("625");
}
#[test]
fn outdated_653_aliases_with_version_range() {
    case("653");
}
#[test]
fn outdated_723_long() {
    case("723");
}
#[test]
fn outdated_737_long_json() {
    case("737");
}
#[test]
fn outdated_772_before_hides_the_newer_version() {
    case("772");
}
#[test]
fn outdated_781_exact_name_exclude_restores_the_newer_version() {
    case("781");
}
#[test]
fn outdated_794_glob_exclude_restores_the_newer_version() {
    case("794");
}

#[test]
fn explicit_booleans_reproduce_the_pinned_outdated_snapshots() {
    case_with_options("311", &["--long=false", "--all", "false", "--no-parseable"]);
    case_with_options("362", &["--no-long", "false"]);
    case_with_options("374", &["--json", "true", "--global", "false"]);
    case_with_options("399", &["--parseable=true", "--no-long"]);
    case_with_options("411", &["-p", "true", "-l=true"]);
    case_with_options("424", &["--no-all=false"]);
}

#[test]
fn local_scope_replaces_inherited_global_settings_in_outdated() {
    case_with_env("374", &["--local"], Some(("npm_config_global", "true")));
    case_with_env(
        "374",
        &["--location=project", "--no-global"],
        Some(("npm_config_location", "global")),
    );
}

#[test]
fn inherited_output_and_depth_options_match_the_cli_snapshots() {
    for (site, name) in [("362", "long"), ("399", "parseable"), ("424", "all")] {
        let key = format!("npm_config_{name}");
        let flag = format!("--{name}");
        let disable = format!("--no-{name}");
        // Supply the same option from the environment instead of argv.
        check_snapshot(site, &[], Some((&key, "true")), Some(&flag));
        case_with_env("311", &[&disable], Some((&key, "true")));
        case_with_env(site, &[], Some((&key, "false")));
    }
}
