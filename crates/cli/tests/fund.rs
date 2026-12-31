// npm/cli workspaces/libnpmfund/test/index.js:1269
#[cfg(unix)]
#[test]
fn filter_by_workspace() {
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::symlink, process::Command};
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, mut pkg: Value| {
        let base = dir.path().join(name);
        fs::create_dir_all(&base).unwrap();
        pkg["version"] = json!("1.0.0");
        fs::write(base.join("package.json"), pkg.to_string()).unwrap();
    };
    write(
        "",
        json!({"name":"root","workspaces":["packages/*"],"dependencies":{"@npmcli/baz":"^1.0.0"}}),
    );
    write(
        "packages/a",
        json!({"name":"a","funding":"http://example.com/a","dependencies":{"@npmcli/foo":"^1.0.0"}}),
    );
    write(
        "packages/b",
        json!({"name":"b","devDependencies":{"@npmcli/bar":"^1.0.0"}}),
    );
    for key in ["foo", "bar", "baz"] {
        write(
            &format!("node_modules/@npmcli/{key}"),
            json!({"name":format!("@npmcli/{key}"),"funding":format!("http://example.com/{key}")}),
        );
    }
    for member in ["a", "b"] {
        symlink(
            format!("../packages/{member}"),
            dir.path().join("node_modules").join(member),
        )
        .unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["fund", "--json", "-w", "a"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"name":"root","version":"1.0.0","length":2,"dependencies":{"a":{"version":"1.0.0","funding":{"url":"http://example.com/a"},"dependencies":{"@npmcli/foo":{"version":"1.0.0","funding":{"url":"http://example.com/foo"}}}}}})
    );
}

// npm/cli workspaces/libnpmfund/test/index.js:105
#[test]
fn loading_tree_from_path() {
    use serde_json::json;
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    for (path, pkg) in [
        (
            "",
            json!({"name":"root","version":"1.0.0","dependencies":{"a":"1.0.0","b":"1.0.0"}}),
        ),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","funding":"http://example.com/a"}),
        ),
        (
            "node_modules/b",
            json!({"name":"b","version":"1.0.0","funding":{"url":"http://example.com/b","type":"Lorem"}}),
        ),
    ] {
        let path = dir.path().join(path);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    assert_eq!(
        modpkg_libnpmfund::read(dir.path(), false).unwrap(),
        json!({"name":"root","version":"1.0.0","dependencies":{
        "a":{"version":"1.0.0","funding":{"url":"http://example.com/a"}},
        "b":{"version":"1.0.0","funding":{"url":"http://example.com/b","type":"Lorem"}}
    },"length":2})
    );
    assert_eq!(
        modpkg_libnpmfund::read(dir.path(), true).unwrap(),
        json!({"length":2})
    );
}

// npm/cli 7acc3775 test/lib/commands/fund.js "fund with no package
// containing funding". fund.js forwards flatOptions to loadActual.
#[test]
fn funding_counts_only_reachable_peer_dependencies() {
    use serde_json::{Value, json};
    use std::{fs, process::Command};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/lib");
    fs::create_dir_all(&dep).unwrap();
    let owner = json!({"name":"app","version":"1.0.0","peerDependencies":{"lib":"^1"}});
    let pkg = json!({"name":"lib","version":"1.0.0","funding":"https://example.invalid/lib"});
    fs::write(root.join("package.json"), owner.to_string()).unwrap();
    fs::write(dep.join("package.json"), pkg.to_string()).unwrap();
    let check = |args: &[&str], count: usize| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env_remove("npm_config_legacy_peer_deps")
            .env_remove("NPM_CONFIG_LEGACY_PEER_DEPS")
            .args(["fund", "--json", "--offline"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["length"], count);
        if count == 0 {
            assert_eq!(report["dependencies"], json!({}));
        } else {
            let funding = &report["dependencies"]["lib"]["funding"];
            assert_eq!(funding["url"], "https://example.invalid/lib");
        }
    };
    check(&[], 1);
    check(&["--legacy-peer-deps"], 0);
    fs::write(root.join(".npmrc"), "legacy-peer-deps=true\n").unwrap();
    check(&[], 0);
    check(&["--no-legacy-peer-deps"], 1);
    check(&["--legacy-peer-deps", "false"], 1);
}

// npm/cli 7acc3775 test/lib/commands/fund.js "fund using pkg name while
// having conflicting versions", extended to ties and invalid argument codes.
#[test]
fn fund_uses_the_first_inventory_match_among_equal_versions() {
    use serde_json::{Value, json};
    use std::{fs, process::Command};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (path, pkg) in [
        (
            "",
            json!({"name":"app","dependencies":{"lib":"1.0.0","z":"1.0.0"}}),
        ),
        (
            "node_modules/z",
            json!({"name":"z","version":"1.0.0","dependencies":{"lib":"1.0.0"}}),
        ),
        (
            "node_modules/lib",
            json!({"name":"lib","version":"1.0.0","funding":[
                {"type":"公益","url":"https://example.invalid/direct"},
                {"type":3,"url":"https://example.invalid/other"}
            ]}),
        ),
        (
            "node_modules/z/node_modules/lib",
            json!({"name":"lib","version":"1.0.0","funding":[
                "https://example.invalid/indirect","https://example.invalid/other"
            ]}),
        ),
    ] {
        let dir = root.join(path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let run = |spec: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(["fund", spec, "--json"])
            .output()
            .unwrap()
    };
    let out = run("lib");
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    // fund.js "fund a package with type and multiple sources".
    assert!(text.starts_with("1: 公益 funding available"), "{text}");
    assert!(text.contains("https://example.invalid/direct"), "{text}");
    assert!(text.contains("2: 3 funding available"), "{text}");
    assert!(!text.contains("https://example.invalid/indirect"), "{text}");

    let out = run("lib@bad tag");
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EINVALIDTAGNAME");
}
