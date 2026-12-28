//! :outdated uses one packument per name but independent contexts per location.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};

fn run(mut cmd: Command, root: &Path, selector: &str, flags: &[&str], status: i32) -> Vec<u8> {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap());
    let mut doc = json!({"name":"demo","dist-tags":{"latest":"3.0.0"},
        "time":{"1.0.0":"2025-01-01","2.0.0":"2025-01-02","2.2.0":"2025-01-03","3.0.0":"2025-01-05"}});
    for version in ["3.0.0", "1.0.1", "2.2.0", "2.0.0", "1.0.0"] {
        doc["versions"][version] = json!({"name":"demo","version":version});
    }
    let server = (!flags.contains(&"--offline"))
        .then(|| registry::serve(listener.try_clone().unwrap(), vec![("200 OK", doc)]));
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
    let result = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_registry", origin)
        .env("npm_config_fetch_timeout", "3000")
        .env("npm_config_fetch_retries", "0")
        .env("npm_config_update_notifier", "false")
        .args(["query", selector, "--silent"])
        .args(flags)
        .output()
        .unwrap();
    if let Some(server) = server {
        assert_eq!(server.join().unwrap()[0].0, "GET /demo");
    }
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(
        result.status.code() == Some(status) && result.stderr.is_empty(),
        "{selector} {flags:?} {result:?}"
    );
    result.stdout
}

fn checked(root: &Path, selector: &str, flags: &[&str], status: i32) -> Vec<u8> {
    let output = run(
        Command::new(env!("CARGO_BIN_EXE_mod")),
        root,
        selector,
        flags,
        status,
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(
            output,
            run(npm, root, selector, flags, status),
            "{selector} {flags:?}"
        );
    }
    output
}

#[test]
fn query_outdated_caches_versions_without_leaking_context_to_unvisited_locations() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for (dir, pkg) in [
        (
            "",
            json!({"name":"app","version":"1.0.0","dependencies":{"demo":"^1.0.0","other":"1"}}),
        ),
        (
            "node_modules/demo",
            json!({"name":"demo","version":"1.0.0"}),
        ),
        (
            "node_modules/other",
            json!({"name":"other","private":true,"version":"1.0.0","dependencies":{"demo":"^2.0.0"}}),
        ),
        (
            "node_modules/other/node_modules/demo",
            json!({"name":"demo","version":"2.0.0"}),
        ),
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("package.json"), pkg.to_string()).unwrap();
    }
    let query = |selector: &str, flags: &[&str]| {
        let output = checked(&root, selector, flags, 0);
        serde_json::from_slice::<Vec<Value>>(&output).unwrap()
    };
    let rows = query(":path(node_modules/demo):outdated,#demo", &[]);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0]["queryContext"]["versions"],
        json!(["1.0.0", "1.0.1", "2.0.0", "2.2.0", "3.0.0"])
    );
    assert_eq!(rows[1]["queryContext"], json!({}));
    let ranges = query("#demo:outdated(in-range),#demo:outdated(out-of-range)", &[]);
    assert_eq!(
        ranges[0]["queryContext"]["outdated"]["inRange"],
        json!([{"from":"","versions":["1.0.1"]}])
    );
    assert_eq!(
        ranges[1]["queryContext"]["outdated"]["outOfRange"],
        json!([{"from":"node_modules/other","versions":["3.0.0"]}])
    );
    let dated = query(":outdated", &["--before=2025-01-03"]);
    assert_eq!(
        dated[0]["queryContext"]["versions"],
        json!(["1.0.0", "2.0.0", "2.2.0"])
    );
    let exempt = query(
        ":outdated",
        &["--before=2025-01-03", "--min-release-age-exclude=demo"],
    );
    assert_eq!(exempt[0]["queryContext"], rows[0]["queryContext"]);
    assert!(query(":outdated()", &[]).is_empty());
    assert!(query(":outdated", &["--offline"]).is_empty());
}

#[test]
fn query_outdated_compares_installed_versions_only_after_filtering_candidates() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let demo = root.join("node_modules/demo");
    fs::create_dir_all(&demo).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","dependencies":{"demo":"*"}}"#,
    )
    .unwrap();
    for (package, summary) in [
        (json!({"name":"demo"}), "Invalid Version:"),
        (
            json!({"name":"demo","version":"bad"}),
            "Invalid Version: bad",
        ),
        (
            json!({"name":"demo","version":"1.0"}),
            "Invalid Version: 1.0",
        ),
    ] {
        fs::write(demo.join("package.json"), package.to_string()).unwrap();
        let result = checked(&root, ":outdated", &[], 1);
        assert_eq!(
            serde_json::from_slice::<Value>(&result).unwrap(),
            json!({"error":{"summary":summary,"detail":""}})
        );
        let dated = checked(&root, ":outdated,#demo", &["--before=2024-01-01"], 0);
        let rows = serde_json::from_slice::<Vec<Value>>(&dated).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["queryContext"], json!({"versions":[]}));
    }
}

#[cfg(unix)]
#[test]
fn query_outdated_skips_both_the_global_root_link_and_its_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let demo = root.join("store/lib/node_modules/demo");
    fs::create_dir_all(&demo).unwrap();
    fs::write(
        demo.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink("store", root.join("alias")).unwrap();
    let output = checked(&root, ":outdated", &["--global", "--prefix=alias"], 0);
    let rows = serde_json::from_slice::<Vec<Value>>(&output).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["location"], "node_modules/demo");
}
