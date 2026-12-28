//! Translated from npm/cli test/lib/commands/audit.js and its TAP snapshots.
//! The numbers are the upstream test sites. Cases share identical filesystem fixtures.
use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::LazyLock};

static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/audit.json")).unwrap());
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

// Only the loopback test server may receive requests. The signed metadata and
// public keys come from npm's fixtures; key delivery uses the legacy registry API.
fn command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            command.env_remove(k);
        }
    }
    command
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("NO_PROXY", "*");
    command
}

fn no_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let result = command(tmp.path())
        .args(["audit", "fix", "--no-package-lock", "--offline"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("EUSAGE"),
        "{result:?}"
    );
}
fn completion(action: Option<&str>) {
    let tmp = tempfile::tempdir().unwrap();
    let mut cmd = command(tmp.path());
    cmd.args(["completion", "--", "mod", "audit"]);
    if let Some(action) = action {
        cmd.arg(action);
    }
    let out = cmd
        .arg("")
        .env("COMP_CWORD", if action.is_some() { "3" } else { "2" })
        .output()
        .unwrap();
    if action == Some("repare") {
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("repare not recognized"),
            "{out:?}"
        );
    } else {
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            if action.is_some() {
                ""
            } else {
                "fix\nsignatures\n"
            }
        );
    }
}

fn case(site: &str) {
    run_case(site, &[]);
}

fn run_case(site: &str, flags: &[&str]) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
    };
    let test = &DATA["cases"][site];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root, &DATA["fixtures"][test["fixture"].as_str().unwrap()]);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let original = test["registry"].as_str().unwrap();
    let prefix = url::Url::parse(original).unwrap().path().to_owned();
    let registry = format!("http://{addr}{prefix}");
    if site == "1695" {
        fs::write(
            root.join(".npmrc"),
            format!("@npmcli:registry=http://{addr}/third-party/\n"),
        )
        .unwrap();
    }
    let mut responses = std::collections::HashMap::new();
    let keys = serde_json::json!({"keys":DATA["keys"][test["keys"].as_str().unwrap()]}).to_string();
    let status = test["status"].as_u64().unwrap();
    responses.insert(format!("{prefix}-/npm/v1/keys"), (status, keys.clone()));
    if site == "1695" {
        responses.insert("/third-party/-/npm/v1/keys".into(), (200, keys));
    }
    for (name, key) in test["packs"].as_object().unwrap() {
        let route = if site == "1695" && name.starts_with("@npmcli/") {
            "/third-party/"
        } else {
            &prefix
        };
        responses.insert(
            format!("{route}{}", name.replace('/', "%2f")),
            (200, DATA["packs"][key.as_str().unwrap()].to_string()),
        );
    }
    let worker = std::thread::spawn(move || {
        for connection in server.incoming() {
            let mut stream = connection.unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let Some(request) = lines.next() else { break };
            let request = request.unwrap();
            assert!(request.starts_with("GET "));
            let path = request.split_whitespace().nth(1).unwrap();
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let (status, body) = responses
                .get(path)
                .unwrap_or_else(|| panic!("Unexpected registry request: {path}"));
            write!(stream,"HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let out = command(root)
        .args(
            test["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap()),
        )
        .args(flags)
        .args(["--registry", &registry, "--fetch-retries=0", "--cache"])
        .arg(root.join("cache"))
        .output()
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    worker.join().unwrap();
    assert_eq!(
        out.status.code(),
        Some(test["code"].as_i64().unwrap() as i32),
        "{out:?}"
    );
    if let Some(error) = test["error"].as_str() {
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{out:?}"
        );
        return;
    }
    let output = String::from_utf8(out.stdout)
        .unwrap()
        .replace(&registry, original);
    if test["expected"].is_object() {
        let mut expected = test["expected"].clone();
        if flags.last() == Some(&"--include-attestations") {
            expected["verified"] = serde_json::json!([]);
        }
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), expected);
    } else if let Some(s) = test["expected"].as_str() {
        let (line, rest) = output.trim_end().split_once('\n').unwrap();
        let (heading, duration) = line.rsplit_once(' ').unwrap();
        duration
            .strip_suffix('s')
            .unwrap()
            .parse::<usize>()
            .unwrap();
        assert_eq!(format!("{heading} xxx\n{rest}"), s);
    } else {
        assert!(output.contains("audited 1 package"));
    }
}
#[test]
fn audit_253_audit_fix_no_package_lock() {
    no_lock();
}

#[test]
fn audit_267_fix() {
    completion(None);
}

#[test]
fn audit_275_subcommand_fix() {
    completion(Some("fix"));
}

#[test]
fn audit_283_subcommand_not_recognized() {
    completion(Some("repare"));
}

#[test]
fn audit_981_with_valid_signatures() {
    case("981");
}

#[test]
fn audit_996_with_min_release_age_set_verifies_installed_versions() {
    case("996");
}

#[test]
fn audit_1016_with_valid_signatures_using_alias() {
    case("1016");
}

#[test]
fn audit_1066_with_multiple_valid_signatures_and_one_invalid() {
    case("1066");
}

#[test]
fn audit_1174_with_bundled_and_peer_deps_and_no_signatures() {
    case("1174");
}

#[test]
fn audit_1189_with_invalid_signatures() {
    case("1189");
}

#[test]
fn audit_1205_with_valid_and_missing_signatures() {
    case("1205");
}

#[test]
fn audit_1223_with_both_invalid_and_missing_signatures() {
    case("1223");
}

#[test]
fn audit_1241_with_multiple_invalid_signatures() {
    case("1241");
}

#[test]
fn audit_1256_with_multiple_missing_signatures() {
    case("1256");
}

#[test]
fn audit_1271_with_signatures_but_no_public_keys() {
    case("1271");
}

#[test]
fn audit_1287_with_signatures_but_the_public_keys_are_expired() {
    case("1287");
}

#[test]
fn audit_1302_with_signatures_but_the_public_keyid_does_not_match() {
    case("1302");
}

#[test]
fn audit_1317_with_keys_but_missing_signature() {
    case("1317");
}

#[test]
fn audit_1335_output_details_about_missing_signatures() {
    case("1335");
}

#[test]
fn audit_1353_json_output_with_valid_signatures() {
    case("1353");
}

#[test]
fn audit_1371_json_output_with_invalid_signatures() {
    case("1371");
}

#[test]
fn audit_1388_json_output_with_invalid_and_missing_signatures() {
    case("1388");
}

#[test]
fn audit_1406_omit_dev_dependencies_with_missing_signature() {
    case("1406");
}

#[test]
fn audit_1424_third_party_registry_without_keys_e404_does_not_verify() {
    case("1424");
}

#[test]
fn audit_1455_third_party_registry_without_keys_e400_does_not_verify() {
    case("1455");
}

#[test]
fn audit_1486_third_party_registry_with_keys_and_signatures() {
    case("1486");
}

#[test]
fn audit_1529_third_party_registry_with_invalid_signatures_errors() {
    case("1529");
}

#[test]
fn audit_1571_third_party_registry_with_keys_and_missing_signatures_errors() {
    case("1571");
}

#[test]
fn audit_1607_third_party_registry_with_sub_path() {
    case("1607");
}

#[test]
fn audit_1651_third_party_registry_with_sub_path_trailing_slash() {
    case("1651");
}

#[test]
fn audit_1695_multiple_registries_with_keys_and_signatures() {
    case("1695");
}

#[test]
fn audit_1749_errors_with_an_empty_install() {
    case("1749");
}

#[test]
fn audit_1800_ignores_optional_dependencies() {
    case("1800");
}

#[test]
fn audit_1816_errors_when_no_installed_dependencies() {
    case("1816");
}

#[test]
fn audit_1828_should_skip_missing_non_prod_deps() {
    case("1828");
}

#[test]
fn audit_1849_should_skip_invalid_pkg_ranges() {
    case("1849");
}

#[test]
fn audit_1877_should_skip_git_specs() {
    case("1877");
}

#[test]
fn audit_1906_errors_for_global_packages() {
    case("1906");
}

#[test]
fn audit_1918_with_invalid_signatures_and_color_output_enabled() {
    case("1918");
}

#[test]
fn audit_2227_verifies_registry_deps_and_ignores_local_workspace_deps() {
    case("2227");
}

#[test]
fn audit_2280_verifies_registry_deps_when_filtering_by_workspace_name() {
    case("2280");
}

#[test]
fn audit_2335_verifies_registry_dep_if_workspaces_is_disabled() {
    case("2335");
}

fn bulk(args: &[&str], range: &'static str) -> std::process::Output {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root, &DATA["project"]);
    let lock = root.join("package-lock.json");
    let initial = fs::read(&lock).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let mut queried = false;
        for stream in server.incoming() {
            let mut connection = stream.unwrap();
            connection
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut input = BufReader::new(&connection);
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            if line.is_empty() {
                break;
            }
            let mut length = 0;
            loop {
                let mut header = String::new();
                assert_ne!(input.read_line(&mut header).unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
                    length = value.trim().parse().unwrap();
                }
            }
            let response=if line.starts_with("POST /-/npm/v1/security/advisories/bulk "){
                let mut body=vec![0;length];
                input.read_exact(&mut body).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(),json!({"test-dep-a":["1.0.0"]}));
                queried=true;
                json!({"test-dep-a":[{"id":100,"severity":"high","title":"Test advisory 100","url":"https://github.com/advisories/GHSA-100","vulnerable_versions":range,"cwe":["cwe-0"],"cvss":{"score":0}}]})
            }else{
                assert!(line.starts_with("GET /test-dep-a "),"{line}");
                json!({"name":"test-dep-a","dist-tags":{"latest":"1.0.1"},"versions":{"1.0.0":{"name":"test-dep-a","version":"1.0.0"},"1.0.1":{"name":"test-dep-a","version":"1.0.1"}},"time":{"1.0.0":"2020-01-01T00:00:00.000Z","1.0.1":"2099-01-01T00:00:00.000Z"}})
            }.to_string();
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )
            .unwrap();
        }
        assert!(queried);
    });
    let out = command(root)
        .arg("audit")
        .args(args)
        .args([
            "--fetch-retries=0",
            "--registry",
            &format!("http://{addr}/"),
        ])
        .output()
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    worker.join().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(initial, fs::read(lock).unwrap());
    out
}

#[test]
fn normal_audit() {
    let out = bulk(&[], "<1.0.1");
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        text.trim_end().replace("mod audit", "npm audit"),
        DATA["human"]
    );
}
#[test]
fn json_audit() {
    let out = bulk(&["--json"], "*");
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        DATA["json"]
    );
}
#[test]
fn blocked_fix_warning() {
    let out = bulk(&["fix", "--min-release-age=30"], "<1.0.1");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "left at a vulnerable version because a fix is newer than the release-age cutoff"
        ),
        "{out:?}"
    );
}
#[test]
fn blocked_fix_details() {
    let out = bulk(&["--json", "--min-release-age=30"], "<1.0.1");
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    let blocked = &result["vulnerabilities"]["test-dep-a"]["fixBlockedByReleaseAge"];
    assert_eq!(blocked["version"], "1.0.1", "{result}");
    assert!(blocked["before"].is_string());
}

#[test]
fn registry_signatures_do_not_count_as_verified_attestations() {
    run_case("1353", &["--include-attestations"]);
    run_case(
        "1353",
        &["--include-attestations", "--no-include-attestations"],
    );
}
