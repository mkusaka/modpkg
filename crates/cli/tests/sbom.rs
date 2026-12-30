//! Translated npm/cli test/lib/commands/sbom.js fixtures.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn write(root: &Path, location: &str, manifest: Value) {
    let dir = root.join(location);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}
fn invoke(root: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("sbom")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}
fn report(root: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&invoke(root, args, true)).unwrap()
}
fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        "",
        json!({"name":"test-npm-sbom","version":"1.0.0","dependencies":{"foo":"^1.0.0","chai":"^1.0.0"}}),
    );
    write(
        root,
        "node_modules/foo",
        json!({"name":"foo","version":"1.0.0","dependencies":{"dog":"^1.0.0"}}),
    );
    write(
        root,
        "node_modules/foo/node_modules/dog",
        json!({"name":"dog","version":"1.0.0"}),
    );
    write(
        root,
        "node_modules/chai",
        json!({"name":"chai","version":"1.0.0"}),
    );
    tmp
}

#[test]
fn basic_sbom() {
    let tmp = fixture();
    let root = tmp.path();
    let data = report(root, &["--sbom-format", "spdx", "--sbom-type=application"]);
    assert_eq!(data["spdxVersion"], "SPDX-2.3");
    assert_eq!(data["packages"].as_array().unwrap().len(), 4);
    assert_eq!(data["packages"][0]["primaryPackagePurpose"], "APPLICATION");
    assert_eq!(data["packages"][1]["name"], "chai");
    assert_eq!(data["packages"][3]["name"], "dog");
    assert_eq!(
        data["relationships"][3],
        json!({"spdxElementId":"SPDXRef-Package-dog-1.0.0","relatedSpdxElement":"SPDXRef-Package-foo-1.0.0","relationshipType":"DEPENDENCY_OF"})
    );
    let data = report(root, &["--sbom-format=cyclonedx"]);
    assert_eq!(data["bomFormat"], "CycloneDX");
    assert_eq!(data["specVersion"], "1.5");
    assert_eq!(data["metadata"]["lifecycles"][0]["phase"], "build");
    assert_eq!(data["components"].as_array().unwrap().len(), 3);
    assert_eq!(
        data["dependencies"][0],
        json!({"ref":"test-npm-sbom@1.0.0","dependsOn":["foo@1.0.0","chai@1.0.0"]})
    );
    assert_eq!(
        data["dependencies"][2],
        json!({"ref":"foo@1.0.0","dependsOn":["dog@1.0.0"]})
    );
}

#[test]
fn omit_and_optional_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        "",
        json!({"name":"root","version":"1.0.0","devDependencies":{"test":"*"},"optionalDependencies":{"a":"*","missing":"*"},"peerDependencies":{"b":"*"}}),
    );
    for name in ["test", "a", "b"] {
        write(
            root,
            &format!("node_modules/{name}"),
            json!({"name":name,"version":"1.0.0"}),
        )
    }
    for (kind, name) in [("dev", "test"), ("optional", "a"), ("peer", "b")] {
        let data = report(root, &["--sbom-format=cyclonedx", "--omit", kind]);
        let items = data["components"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i["name"] != name));
    }
    // npm/cli config buildOmitList: include wins even over a later
    // omission, and unrecognized list values are dropped with a warning.
    let format = "--sbom-format=cyclonedx";
    let include = "--include=optional";
    let args = [format, include, "--omit=dev", "--omit=optional"];
    let data = report(root, &args);
    let items = data["components"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().any(|item| item["name"] == "a"));
    assert!(items.iter().all(|item| item["name"] != "test"));
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["sbom", format, "--omit=unknown", "--omit=dev"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid config omit"));
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["components"].as_array().unwrap().len(), 2);
}

#[test]
fn missing_format_lock_or_dependency_and_invalid_dependency() {
    let tmp = fixture();
    let root = tmp.path();
    assert!(invoke(root, &[], false).contains("--sbom-format"));
    assert!(
        invoke(root, &["--sbom-format=spdx", "--package-lock-only"], false)
            .contains("package-lock.json")
    );
    write(
        root,
        "",
        json!({"name":"test-npm-sbom","version":"1.0.0","dependencies":{"foo":"2","missing":"*"}}),
    );
    let error = invoke(root, &["--sbom-format=cyclonedx"], false);
    assert!(error.contains("ESBOMPROBLEMS"));
    assert!(error.contains("missing: missing@*"));
    assert!(error.contains("invalid: foo@1.0.0"));
}

#[test]
fn alias_deduplication_integrity_and_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg =
        json!({"name":"app","version":"1.0.0","dependencies":{"foo":"1","alias":"npm:foo@1"}});
    let foo = json!({"name":"foo","version":"1.0.0","license":"MIT","author":{"name":"Fixture"},"integrity":"sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=",
        "resolved":"https://user:pass@example.invalid/foo.tgz?token=private"});
    write(root, "", pkg.clone());
    fs::write(root.join("package-lock.json"),json!({"name":"app","version":"1.0.0","lockfileVersion":3,"packages":{"":pkg,"node_modules/alias":foo,"node_modules/foo":foo}}).to_string()).unwrap();
    let data = report(root, &["--sbom-format=cyclonedx", "--package-lock-only"]);
    assert_eq!(data["metadata"]["lifecycles"][0]["phase"], "pre-build");
    assert_eq!(data["components"].as_array().unwrap().len(), 1);
    assert_eq!(data["dependencies"][0]["dependsOn"], json!(["foo@1.0.0"]));
    let child = &data["components"][0];
    assert_eq!(child["purl"], "pkg:npm/foo@1.0.0");
    assert_eq!(child["author"], "Fixture");
    assert_eq!(child["licenses"][0]["license"]["id"], "MIT");
    assert_eq!(child["hashes"][0]["alg"], "SHA-256");
    assert_eq!(
        child["hashes"][0]["content"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(!data.to_string().contains("pass"));
    assert!(!data.to_string().contains("token"));
    let data = report(root, &["--sbom-format=spdx", "--package-lock-only"]);
    assert_eq!(data["packages"].as_array().unwrap().len(), 2);
    assert_eq!(data["relationships"].as_array().unwrap().len(), 2);
    assert_eq!(data["packages"][1]["checksums"][0]["algorithm"], "SHA256");
}

#[test]
fn workspaces_and_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":"root","version":"1.0.0","workspaces":["packages/*"]});
    let a = json!({"name":"a","version":"1.0.0","dependencies":{"dog":"^1.0.0"}});
    let b = json!({"name":"b","version":"1.0.0"});
    write(dir, "", root.clone());
    write(dir, "packages/a", a.clone());
    write(dir, "packages/b", b.clone());
    let lock = json!({"name":"root","version":"1.0.0","lockfileVersion":3,"packages":{
        "":root,"node_modules/a":{"link":true,"resolved":"packages/a"},"node_modules/b":{"link":true,"resolved":"packages/b"},
        "node_modules/dog":{"version":"1.0.0"},"packages/a":a,"packages/b":b
    }});
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    let list = |flags: &[&str]| {
        let mut args = vec!["--package-lock-only", "--sbom-format=spdx"];
        args.extend_from_slice(flags);
        report(dir, &args)["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(list(&[]), ["root", "dog", "a", "b"]);
    assert_eq!(list(&["--no-workspaces"]), ["root"]);
    assert_eq!(list(&["-w", "a"]), ["root", "dog", "a"]);
    assert_eq!(list(&["-w", "b"]), ["root", "b"]);
    let selected = report(
        dir,
        &[
            "--package-lock-only",
            "--workspace=a",
            "--sbom-format=cyclonedx",
            "--sbom-format",
            "spdx",
            "--sbom-type=application",
        ],
    );
    let packages = selected["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[0]["primaryPackagePurpose"], "APPLICATION");
    let all = report(dir, &["--package-lock-only", "--sbom-format=spdx"]);
    assert_eq!(all["packages"][0]["primaryPackagePurpose"], "LIBRARY");
}

// npm's package-lock-only is a Boolean, including the negated spelling.
// A different locked version makes the selected tree observable.
#[test]
fn explicit_lock_only_values_select_the_expected_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"app","version":"1.0.0","dependencies":{"leaf":"*"}});
    write(root, "", pkg.clone());
    write(
        root,
        "node_modules/leaf",
        json!({"name":"leaf","version":"2.0.0"}),
    );
    let format = "--sbom-format=spdx";
    let error = invoke(root, &[format, "--no-package-lock-only=false"], false);
    assert!(error.contains("package-lock.json file is required"));
    let version = |args: &[&str]| report(root, args)["packages"][1]["versionInfo"].clone();
    assert_eq!(version(&[format, "--package-lock-only=false"]), "2.0.0");
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg, "node_modules/leaf":{"version":"1.0.0"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let yes = "--package-lock-only";
    let no = "--no-package-lock-only";
    assert_eq!(version(&[format, "--package-lock-only=true"]), "1.0.0");
    assert_eq!(version(&[yes, "true", format]), "1.0.0");
    assert_eq!(version(&[format, yes, "false"]), "2.0.0");
    assert_eq!(version(&[format, no, "false"]), "1.0.0");
    assert_eq!(version(&[format, yes, no]), "2.0.0");
    assert_eq!(version(&[format, no, yes]), "1.0.0");
    let bad = invoke(root, &[format, "--package-lock-only=invalid"], false);
    assert!(bad.contains("expected a boolean config value"), "{bad}");
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}

// npm/cli test/lib/commands/sbom.js "lock file only - missing lock file"
// and lib/commands/sbom.js SBOM.exec's loadVirtual rejection handler.
#[test]
fn sbom_lock_read_errors_share_the_missing_lock_usage_error() {
    let tmp = fixture();
    let root = tmp.path();
    let args = ["--sbom-format=spdx", "--package-lock-only"];
    let missing = invoke(root, &args, false);
    assert!(missing.contains("EUSAGE"), "{missing}");
    assert!(missing.contains("package-lock.json file is required"));
    assert!(missing.contains("--sbom-format"));
    let path = root.join("package-lock.json");
    fs::write(&path, "{").unwrap();
    let invalid = invoke(root, &args, false);
    assert!(invalid.contains("EUSAGE"), "{invalid}");
    assert!(invalid.contains("package-lock.json file is required"));
    assert!(invalid.contains("--sbom-format"));
    assert!(!invalid.contains("EJSONPARSE"));
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
}

// npm/cli test/lib/base-cmd.js strict-npmrc validation runs before
// lib/commands/sbom.js can reject a missing --sbom-format.
#[test]
fn sbom_validates_config_before_selecting_a_format() {
    let tmp = fixture();
    let root = tmp.path();
    let file = root.join("user.conf");
    fs::write(&file, "unknown-cli-demo=nonpublic-value\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["sbom", "--strict-npmrc", "--userconfig"])
        .arg(file)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(error.contains("EUNKNOWNCONFIG"), "{error}");
    assert!(!error.contains("nonpublic-value"));
    assert!(!error.contains("--sbom-format"));
    assert!(out.stdout.is_empty());
}
