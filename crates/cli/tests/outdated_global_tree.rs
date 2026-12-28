//! npm/cli lib/commands/outdated.js #getEdgesOut and #getEdgesIn in global mode.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    thread,
};

fn packument(name: &str) -> Value {
    let latest = if name == "parent" { "1.0.0" } else { "2.0.0" };
    let mut document = json!({"name":name,"dist-tags":{"latest":latest},"versions":{}});
    for version in ["1.0.0", "1.1.0", "2.0.0"] {
        document["versions"][version] = json!({"name":name,"version":version});
        if version == latest {
            break;
        }
    }
    document
}

fn run(
    mut command: Command,
    root: &Path,
    args: &[&str],
    expected: &[&str],
    status: i32,
    inherited: Option<(&str, &str)>,
) -> String {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry_url = format!("http://{}/", listener.local_addr().unwrap());
    let count = expected.len();
    let server = if let [name] = expected {
        registry::serve(listener, vec![("200 OK", packument(name))])
    } else {
        // npm can request the two packs concurrently in either order.
        thread::spawn(move || {
            let mut requests = Vec::new();
            for _ in 0..count {
                let mut stream = registry::accept(&listener);
                let mut lines = BufReader::new(&stream).lines();
                let line = lines.next().unwrap().unwrap();
                let path = line.split_whitespace().nth(1).unwrap();
                let name = path.strip_prefix('/').unwrap();
                assert!(matches!(name, "parent" | "child"), "{line}");
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let body = packument(name).to_string();
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                requests.push((format!("GET {path}"), Value::Null));
            }
            requests
        })
    };
    command.env_clear().current_dir(root);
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
    command.arg("outdated");
    if let Some((key, value)) = inherited {
        let other = home.path().join("other");
        fs::create_dir_all(other.join("lib")).unwrap();
        command.env(key, value).env("npm_config_prefix", &other);
    } else {
        command.arg("--global");
    }
    let output = command
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_registry", registry_url)
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_fetch_timeout", "3000")
        .args(["--json", "--long", "--prefix"])
        .arg(root.join("store"))
        .args(args)
        .output()
        .unwrap();
    // A fixture timeout can be a client-side failure before the first
    // request. Keep the client and its diagnostics visible in that case.
    let client = command.get_program();
    let received = server.join().unwrap_or_else(|_| {
        panic!("registry failed for {client:?} {args:?}, expected {expected:?}: {output:?}")
    });
    let mut requests: Vec<_> = received.into_iter().map(|r| r.0).collect();
    requests.sort();
    assert_eq!(
        requests,
        expected
            .iter()
            .map(|name| format!("GET /{name}"))
            .collect::<Vec<_>>(),
        "{client:?} {args:?}: {output:?}"
    );
    assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn compare(args: &[&str], requests: &[&str], status: i32) -> Value {
    compare_scope(args, requests, status, None)
}

fn compare_scope(
    args: &[&str],
    requests: &[&str],
    status: i32,
    inherited: Option<(&str, &str)>,
) -> Value {
    let temp = tempfile::tempdir().unwrap();
    // macOS temporary roots can start with the /var -> /private/var
    // alias. Exercise the ordinary Node here and the Link separately.
    #[cfg(unix)]
    let root = temp.path().canonicalize().unwrap();
    #[cfg(not(unix))]
    let root = temp.path().to_owned();
    compare_at(&root, args, requests, status, inherited)
}

fn compare_at(
    root: &Path,
    args: &[&str],
    requests: &[&str],
    status: i32,
    inherited: Option<(&str, &str)>,
) -> Value {
    let modules = if cfg!(windows) {
        "store/node_modules"
    } else {
        "store/lib/node_modules"
    };
    let parent = root.join(modules).join("parent");
    let child = parent.join("node_modules/child");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        parent.join("package.json"),
        r#"{"name":"parent","version":"1.0.0","dependencies":{"child":"^1","absent":"^1"}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();

    let output = run(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        args,
        requests,
        status,
        inherited,
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(
            output,
            run(npm, root, args, requests, status, inherited),
            "{args:?}"
        );
    }
    serde_json::from_str(&output).unwrap()
}

#[test]
fn global_all_reads_installed_children_without_the_parent_range() {
    let data = compare(&["--all"], &["child", "parent"], 1);
    assert_eq!(data.as_object().unwrap().len(), 1);
    let child = &data["child"];
    assert_eq!(child["current"], "1.0.0");
    assert_eq!(child["wanted"], "2.0.0");
    assert_eq!(child["latest"], "2.0.0");
    assert_eq!(child["dependent"], "global");
    assert_eq!(child["dependedByLocation"], "global");
    assert_eq!(child["type"], "dependencies");
}

#[test]
fn global_top_level_and_explicit_names_keep_distinct_selectors() {
    assert_eq!(compare(&[], &["parent"], 0), json!({}));
    let data = compare(&["child"], &["child"], 1);
    assert_eq!(data["child"]["wanted"], "1.1.0");
    assert_eq!(data["child"]["dependent"], "parent");
    assert_eq!(data["child"]["dependedByLocation"], "node_modules/parent");
}

#[test]
fn explicit_prefix_wins_when_global_scope_is_inherited() {
    for setting in [
        ("npm_config_global", "true"),
        ("npm_config_location", "global"),
    ] {
        let data = compare_scope(&["--all"], &["child", "parent"], 1, Some(setting));
        assert_eq!(data["child"]["dependent"], "global");
    }
}

#[test]
fn global_name_filter_takes_precedence_over_all() {
    let data = compare(&["--all", "child"], &["child"], 1);
    assert_eq!(data["child"]["wanted"], "1.1.0");
    assert_eq!(data["child"]["dependent"], "parent");
    let missing = compare(&["--all", "absent"], &[], 0);
    assert_eq!(missing, json!({}));
}

// npm/cli 7acc3775 workspaces/arborist/lib/arborist/load-actual.js
// resolves node_modules from node.realpath even for --prefix aliases.
#[cfg(unix)]
#[test]
fn global_locations_use_the_real_store_under_a_symlinked_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("actual");
    fs::create_dir(&store).unwrap();
    std::os::unix::fs::symlink(&store, temp.path().join("store")).unwrap();
    // Link.children is empty, but explicit names use inventory edgesIn.
    assert_eq!(compare_at(temp.path(), &[], &[], 0, None), json!({}));
    let named = compare_at(temp.path(), &["child"], &["child"], 1, None);
    assert_eq!(named["child"]["wanted"], "1.1.0");
    assert_eq!(named["child"]["dependent"], "parent");
    let data = compare_at(temp.path(), &["--all"], &["child", "parent"], 1, None);
    let child = store.join("lib/node_modules/parent/node_modules/child");
    let expected = child.canonicalize().unwrap();
    assert_eq!(data["child"]["location"], json!(expected));
}
