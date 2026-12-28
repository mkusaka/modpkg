//! npm/cli lib/commands/outdated.js #trackEdge uses the dependent's target.
#[path = "support/registry.rs"]
mod loopback;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let write = |path: &str, data: Value| {
        let path = root.join(path);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), data.to_string()).unwrap();
    };
    write(
        "",
        json!({"name":"team","workspaces":["packages/*"],"dependencies":{"direct":"1"}}),
    );
    write(
        "node_modules/direct",
        json!({"name":"direct","version":"1.0.0","dependencies":{"nested":"1"}}),
    );
    write(
        "node_modules/nested",
        json!({"name":"nested","version":"1.0.0"}),
    );
    for name in ["a", "b"] {
        let leaf = format!("leaf-{name}");
        write(
            &format!("packages/{name}"),
            json!({"name":name,"version":"1.0.0","dependencies":{(leaf.clone()):"1"}}),
        );
        write(
            &format!("node_modules/{leaf}"),
            json!({"name":leaf,"version":"1.0.0"}),
        );
        let link = root.join("node_modules").join(name);
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("../packages/{name}"), link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(root.join("packages").join(name), link).unwrap();
    }
    temp
}

fn report(root: &Path, mut command: Command, args: &[&str], name: &str) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let body = json!({
        "name":name,"dist-tags":{"latest":"1.1.0"},
        "versions":{"1.1.0":{"name":name,"version":"1.1.0"}}
    });
    let server = loopback::serve(listener, vec![("200 OK", body)]);
    let output = command
        .current_dir(root)
        .env("NO_PROXY", "127.0.0.1")
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_update_notifier", "false")
        .args(["outdated", "--json", "--registry", &url])
        .args(["--fetch-retries=0", "--fetch-timeout=3000"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
    let requests = server.join().unwrap();
    assert_eq!(requests[0].0, format!("GET /{name}"), "{args:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn workspace_root_dependencies_contribute_their_outgoing_edges_only() {
    let temp = fixture();
    #[cfg(windows)]
    let root = temp.path();
    #[cfg(not(windows))]
    let root = &temp.path().canonicalize().unwrap();
    for (args, name, dependent) in [
        (
            vec!["--workspace=a", "--include-workspace-root"],
            "leaf-a",
            "a",
        ),
        (vec!["--workspace=b"], "leaf-b", "b"),
        (
            vec!["--workspace=a", "--include-workspace-root", "nested"],
            "nested",
            "direct",
        ),
        (vec!["--no-workspaces", "--all"], "nested", "direct"),
    ] {
        let actual = report(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args, name);
        assert_eq!(
            actual,
            json!({(name):{
                "current":"1.0.0","wanted":"1.1.0","latest":"1.1.0",
                "location":root.join("node_modules").join(name),"dependent":dependent
            }}),
            "{args:?}"
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, report(root, npm, &args, name), "{args:?}");
        }
    }
}

#[test]
fn configured_filter_keeps_the_dependent_location_in_long_json() {
    let temp = fixture();
    #[cfg(windows)]
    let root = temp.path();
    #[cfg(not(windows))]
    let root = &temp.path().canonicalize().unwrap();
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    for (args, member) in [
        (vec!["--long"], "a"),
        (vec!["--long", "--workspace=b"], "b"),
    ] {
        let name = format!("leaf-{member}");
        let actual = report(root, Command::new(env!("CARGO_BIN_EXE_mod")), &args, &name);
        assert_eq!(
            actual,
            json!({(name.clone()):{
                "current":"1.0.0","wanted":"1.1.0","latest":"1.1.0",
                "location":root.join("node_modules").join(&name),"dependent":member,
                "type":"dependencies","dependedByLocation":format!("packages/{member}")
            }}),
            "{args:?}"
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(oracle);
            assert_eq!(actual, report(root, npm, &args, &name), "{args:?}");
        }
    }
}
