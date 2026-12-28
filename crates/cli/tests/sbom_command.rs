//! npm/cli test/lib/commands/sbom.js with its pinned TAP snapshots.
//! Normalize dynamic output using the same cleanSnapshot values as npm.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn package(root: &Path, dir: &str, name: &str, version: &str, dependencies: Value) {
    let dir = root.join(dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("package.json"),
        json!({"name":name,"version":version,"dependencies":dependencies}).to_string(),
    )
    .unwrap();
}
fn sbom(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .arg("sbom")
        .args(args)
        .output()
        .unwrap()
}
fn verify(root: &Path, args: &[&str], key: &str) {
    let expected: Value = serde_json::from_str(include_str!("fixtures/sbom-command.json")).unwrap();
    let out = sbom(root, args);
    assert!(out.status.success(), "{out:?}");
    let mut value: Value = serde_json::from_slice(&out.stdout).unwrap();
    let uuid = "12345678-90ab-cdef-1234-567890abcdef";
    let timestamp = "2020-01-01T00:00:00.000Z";
    if value.get("SPDXID").is_some() {
        value["documentNamespace"] =
            format!("http://spdx.org/spdxdocs/test-npm-sbom-1.0.0-{uuid}").into();
        value["creationInfo"]["created"] = timestamp.into();
        value["creationInfo"]["creators"] = json!(["Tool: npm/cli-10.0.0"]);
    } else {
        value["serialNumber"] = format!("urn:uuid:{uuid}").into();
        value["metadata"]["timestamp"] = timestamp.into();
        value["metadata"]["tools"][0]["version"] = "10.0.0".into();
    }
    // Keep the producing tool's identity instead of claiming npm produced this SBOM.
    let mut reference = expected[key].clone();
    if key == "cyclonedx" {
        reference["metadata"]["tools"][0]["vendor"] = "modpkg".into();
    }
    assert_eq!(value, reference);
}
#[test]
fn duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(
        root,
        "",
        "test-npm-sbom",
        "1.0.0",
        json!({"foo":"^1.0.0","bar":"^1.0.0","chai":"^2.0.0"}),
    );
    for name in ["foo", "bar"] {
        let parent = format!("node_modules/{name}");
        package(root, &parent, name, "1.0.0", json!({"chai":"^1.0.0"}));
        package(
            root,
            &format!("{parent}/node_modules/chai"),
            "chai",
            "1.0.0",
            json!({}),
        );
    }
    package(root, "node_modules/chai", "chai", "2.0.0", json!({}));
    for format in ["spdx", "cyclonedx"] {
        verify(root, &["--sbom-format", format], format);
    }
}
#[test]
fn extraneous() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, "", "test-npm-ls", "1.0.0", json!({"foo":"^1.0.0"}));
    package(
        root,
        "node_modules/foo",
        "foo",
        "1.0.0",
        json!({"dog":"^1.0.0"}),
    );
    package(
        root,
        "node_modules/foo/node_modules/dog",
        "dog",
        "1.0.0",
        json!({}),
    );
    package(root, "node_modules/chai", "chai", "1.0.0", json!({}));
    verify(root, &["--sbom-format", "spdx"], "extraneous");
}
#[test]
fn missing_options() {
    let tmp = tempfile::tempdir().unwrap();
    for (args, msg) in [
        (
            vec![],
            "Must specify --sbom-format flag with one of: cyclonedx, spdx.",
        ),
        (
            vec!["--sbom-format=spdx", "--package-lock-only"],
            "A package-lock.json file is required in package-lock-only mode",
        ),
    ] {
        package(
            tmp.path(),
            "",
            if args.is_empty() {
                "test-npm-sbom"
            } else {
                "test-npm-ls"
            },
            "1.0.0",
            json!({"foo":"^1.0.0","chai":"^1.0.0"}),
        );
        let out = sbom(tmp.path(), &args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(err.contains("EUSAGE") && err.contains(msg), "{err}");
    }
}

// npm/cli test/lib/commands/sbom.js:483 uses real workspace links.
fn verify_workspaces(args: &[&str], key: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"),json!({"name":"workspaces-tree","version":"1.0.0","workspaces":["./a","./b","./d","./group/*"],"dependencies":{"pacote":"1.0.0"}}).to_string()).unwrap();
    for name in ["c", "bar", "baz", "pacote"] {
        package(
            root,
            &format!("node_modules/{name}"),
            name,
            "1.0.0",
            json!({}),
        );
    }
    package(
        root,
        "node_modules/foo",
        "foo",
        "1.1.1",
        json!({"bar":"^1.0.0"}),
    );
    for path in ["a", "b", "d", "group/e", "group/f"] {
        let name = path.split('/').next_back().unwrap();
        let deps = match path {
            "a" => json!({"c":"^1.0.0","d":"^1.0.0"}),
            "d" => json!({"foo":"^1.1.1"}),
            _ => json!({}),
        };
        package(root, path, name, "1.0.0", deps);
        let link = root.join("node_modules").join(name);
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("../{path}"), link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(format!("../{path}").replace('/', "\\"), link).unwrap();
    }
    fs::write(root.join("a/package.json"),json!({"name":"a","version":"1.0.0","dependencies":{"c":"^1.0.0","d":"^1.0.0"},"devDependencies":{"baz":"^1.0.0"}}).to_string()).unwrap();
    verify(root, args, key);
}

#[test]
fn workspaces_default() {
    verify_workspaces(&["--sbom-format", "spdx"], "workspace_default");
}

#[test]
fn workspaces_disabled() {
    verify_workspaces(
        &["--sbom-format", "spdx", "--no-workspaces"],
        "workspace_disabled",
    );
}

#[test]
fn workspace_filter() {
    verify_workspaces(&["--sbom-format", "spdx", "--workspace=a"], "workspace_a");
}

#[test]
fn multiple_workspaces() {
    verify_workspaces(
        &["--sbom-format", "spdx", "--workspace=e", "--workspace=f"],
        "multiple",
    );
}
