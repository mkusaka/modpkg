//! npm sorts the table by name, but JSON.stringify promotes integer keys.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    thread,
};

fn doc(name: &str) -> Value {
    if name == "timed" {
        let data: Value = serde_json::from_str(include_str!("fixtures/outdated.json")).unwrap();
        return data["packs"]["timed"].clone();
    }
    json!({"name":name,"dist-tags":{"latest":"1.1.0"},
        "versions":{"1.1.0":{"name":name,"version":"1.1.0"}}})
}

fn seed(root: &Path, names: &[&str], shared: bool) {
    let mut manifest = json!({"name":"app","version":"1.0.0","dependencies":{}});
    for name in names {
        manifest["dependencies"][*name] = json!("^1.0.0");
        let path = root.join("node_modules").join(name);
        fs::create_dir_all(&path).unwrap();
        let mut data = json!({"name":name,"version":"1.0.0"});
        if shared {
            data["dependencies"] = json!({"tool":"^1.0.0"});
        }
        fs::write(path.join("package.json"), data.to_string()).unwrap();
    }
    if shared {
        fs::create_dir_all(root.join("node_modules/tool")).unwrap();
        fs::write(
            root.join("node_modules/tool/package.json"),
            r#"{"name":"tool","version":"1.0.0"}"#,
        )
        .unwrap();
    }
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
}

fn compare(root: &Path, args: &[&str], names: &'static [&'static str]) -> String {
    let run = |mut command: Command, shared_requests: usize| {
        let home = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}/", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            if let [name] = names {
                // npm looks up the same package for each of its three
                // dependents. The native client reuses the first response.
                let worker =
                    registry::serve(listener, vec![("200 OK", doc(name)); shared_requests]);
                for (request, _) in worker.join().unwrap() {
                    assert_eq!(request, format!("GET /{name}"));
                }
                return;
            }
            let mut pending: BTreeSet<_> = names.iter().copied().collect();
            while !pending.is_empty() {
                let mut reader = BufReader::new(registry::accept(&listener));
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let name = line
                    .trim_end()
                    .strip_prefix("GET /")
                    .unwrap()
                    .strip_suffix(" HTTP/1.1")
                    .unwrap();
                assert!(pending.remove(name), "{name}");
                let body = doc(name).to_string();
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                write!(reader.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        command.current_dir(root).env_clear();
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
        let output = command
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("npm_config_userconfig", home.path().join("user.npmrc"))
            .env("npm_config_globalconfig", home.path().join("global.npmrc"))
            .env("npm_config_update_notifier", "false")
            .env("npm_config_registry", origin)
            .env("npm_config_fetch_retries", "0")
            .env("npm_config_fetch_timeout", "3000")
            .arg("outdated")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        worker.join().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")), 1);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(
            actual,
            run(npm, if names == ["tool"] { 3 } else { 1 }),
            "{args:?}"
        );
    }
    actual
}

#[test]
fn canonical_indices_move_ahead_of_other_json_names_only() {
    const NAMES: &[&str] = &["10", "2", "a-test", "a", "a_test"];
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    seed(&root, NAMES, false);
    let json: Value = serde_json::from_str(&compare(&root, &["--json"], NAMES)).unwrap();
    assert_eq!(
        json.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["2", "10", "a", "a_test", "a-test"]
    );
    let parse = compare(&root, &["--parseable"], NAMES);
    let lines: Vec<_> = parse.lines().collect();
    assert_eq!(lines.len(), 5);
    for (line, name) in lines.into_iter().zip(["10", "2", "a", "a_test", "a-test"]) {
        assert!(line.contains(&format!(":{name}@1.1.0:")), "{line}");
    }
}

#[test]
fn grouped_entries_are_sorted_by_dependent_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    seed(&root, &["a-test", "a_test", "a"], true);
    let json: Value =
        serde_json::from_str(&compare(&root, &["--json", "tool"], &["tool"])).unwrap();
    let rows = json["tool"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["dependent"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["a", "a_test", "a-test"]
    );
}

#[test]
fn release_exclusions_keep_earlier_exact_and_glob_patterns() {
    // Extend npm/cli test/lib/commands/outdated.js:781,794 with a second
    // unrelated value. Both the equal-sign and separate forms must append.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    seed(&root, &["timed"], false);
    for flags in [
        [
            "--min-release-age-exclude=timed",
            "--min-release-age-exclude",
            "other",
        ],
        [
            "--min-release-age-exclude",
            "tim*",
            "--min-release-age-exclude=unrelated",
        ],
    ] {
        let mut args = vec!["--json", "--before=2020-03-01T00:00:00.000Z"];
        args.extend(flags);
        let data: Value = serde_json::from_str(&compare(&root, &args, &["timed"])).unwrap();
        assert_eq!(data["timed"]["wanted"], "1.0.0");
        assert_eq!(data["timed"]["latest"], "2.0.0");
    }
}

#[test]
fn grouped_entries_use_english_collation_for_local_dependents() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    seed(&root, &["øzone", "æther", "alpha"], true);
    let json: Value =
        serde_json::from_str(&compare(&root, &["--json", "tool"], &["tool"])).unwrap();
    let rows = json["tool"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["dependent"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["æther", "alpha", "øzone"]
    );
}
