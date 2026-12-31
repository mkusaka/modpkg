//! Fresh v3 hidden cache versus stale or absent installed metadata.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, SystemTime},
};

fn listing(root: &Path, mut command: Command) -> Value {
    let home = tempfile::tempdir().unwrap();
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
        .args([
            "ls",
            "--all",
            "--json",
            "--long",
            "--offline",
            "--ignore-scripts",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn fresh_hidden_long_metadata_is_display_only() {
    for state in ["valid", "stale", "missing"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root_manifest = root.join("package.json");
        let mut deps = serde_json::Map::new();
        let mut lock = serde_json::Map::new();
        let mut original = Vec::new();
        for name in ["dep", "@scope/leaf"] {
            let folder = root.join("node_modules").join(name);
            fs::create_dir_all(&folder).unwrap();
            let package = json!({"name":name,"version":"1.0.0","contributors":[{"name":"Local"}],
                                 "description":"Live manifest","license":"MIT"});
            let path = folder.join("package.json");
            let bytes = serde_json::to_vec(&package).unwrap();
            fs::write(&path, &bytes).unwrap();
            original.push((path, bytes));
            deps.insert(name.into(), json!("1.0.0"));
            lock.insert(format!("node_modules/{name}"),
                json!({"version":"1.0.0","license":"MIT",
                    "integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
                    "resolved":format!("https://registry.npmjs.org/{name}/-/{}-1.0.0.tgz", name.rsplit('/').next().unwrap())}));
        }
        let root_bytes = serde_json::to_vec(&json!({"name":"app","version":"1.0.0",
            "description":"Live project root","dependencies":deps}))
        .unwrap();
        fs::write(&root_manifest, &root_bytes).unwrap();
        original.push((root_manifest, root_bytes));
        let hidden = root.join("node_modules/.package-lock.json");
        let stamp = if state == "valid" {
            SystemTime::UNIX_EPOCH
                + Duration::from_secs(
                    SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                        + 10,
                )
        } else {
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000)
        };
        if state != "missing" {
            let bytes = serde_json::to_vec(&json!({"name":"app","version":"1.0.0",
                "lockfileVersion":3,"requires":true,"packages":lock}))
            .unwrap();
            fs::write(&hidden, &bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&hidden)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
            original.push((hidden.clone(), bytes));
        }
        let actual = listing(&root, Command::new(env!("CARGO_BIN_EXE_mod")));
        assert_eq!(actual["description"], "Live project root", "{state}");
        for name in ["dep", "@scope/leaf"] {
            let item = &actual["dependencies"][name];
            assert_eq!(item["name"], name, "{state}");
            assert_eq!(item["version"], "1.0.0", "{state}");
            assert_eq!(
                item.get("contributors").is_some(),
                state != "valid",
                "{state}: {item}"
            );
            assert_eq!(
                item.get("description").is_some(),
                state != "valid",
                "{state}: {item}"
            );
        }
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, listing(&root, npm), "{state}");
        }
        for (path, bytes) in original {
            assert_eq!(fs::read(path).unwrap(), bytes, "{state}");
        }
        if state == "missing" {
            assert!(!hidden.exists());
        } else {
            assert_eq!(hidden.metadata().unwrap().modified().unwrap(), stamp);
        }
    }
}

/// The accepted-hidden projection must never become a way to override a
/// rejected installed identity or source. The intentionally stricter native
/// cache validation is tested independently, not by claiming npm parity for
/// conflicting fresh records.
#[test]
fn rejected_fresh_hidden_rows_keep_live_projection() {
    for state in ["version", "provenance", "malformed-source"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let modules = root.join("node_modules");
        let child = modules.join("dep");
        fs::create_dir_all(&child).unwrap();
        let root_manifest = root.join("package.json");
        let package = child.join("package.json");
        let hidden = modules.join(".package-lock.json");
        let root_bytes = br#"{"name":"app","version":"1.0.0","dependencies":{"dep":"^1.0.0"}}"#;
        let live = json!({"name":"dep","version":"1.1.0","description":"Live manifest",
            "contributors":[{"name":"Local"}],"resolved":"https://registry.npmjs.org/dep/-/dep-1.1.0.tgz"});
        let live_bytes = serde_json::to_vec(&live).unwrap();
        fs::write(&root_manifest, root_bytes).unwrap();
        fs::write(&package, &live_bytes).unwrap();
        let mut row = json!({"version":"1.1.0","license":"MIT",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.1.0.tgz",
            "integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="});
        match state {
            "version" => row["version"] = json!("1.0.0"),
            "provenance" => {
                row["resolved"] = json!("https://registry.npmjs.org/dep/-/different-1.1.0.tgz")
            }
            "malformed-source" => row["resolved"] = json!(17),
            _ => unreachable!(),
        }
        let bytes = serde_json::to_vec(&json!({"name":"app","version":"1.0.0",
            "lockfileVersion":3,"requires":true,"packages":{"node_modules/dep":row}}))
        .unwrap();
        fs::write(&hidden, &bytes).unwrap();
        let stamp = SystemTime::UNIX_EPOCH
            + Duration::from_secs(
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    + 10,
            );
        fs::File::options()
            .write(true)
            .open(&hidden)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        let output = listing(&root, Command::new(env!("CARGO_BIN_EXE_mod")));
        let dep = &output["dependencies"]["dep"];
        assert_eq!(dep["version"], "1.1.0", "{state}: {dep}");
        assert_eq!(dep["description"], live["description"], "{state}: {dep}");
        assert_eq!(dep["contributors"], live["contributors"], "{state}: {dep}");
        assert_eq!(dep["resolved"], live["resolved"], "{state}: {dep}");
        assert_eq!(fs::read(&root_manifest).unwrap(), root_bytes, "{state}");
        assert_eq!(fs::read(&package).unwrap(), live_bytes, "{state}");
        assert_eq!(fs::read(&hidden).unwrap(), bytes, "{state}");
        assert_eq!(
            hidden.metadata().unwrap().modified().unwrap(),
            stamp,
            "{state}"
        );
    }
}

/// A public lock may decorate a scanned package, but absent a validated
/// hidden lock it cannot supply the long JSON manifest's enumerable fields.
#[test]
fn public_lock_without_hidden_keeps_live_listing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let modules = root.join("node_modules");
    let child = modules.join("dep");
    fs::create_dir_all(&child).unwrap();
    let root_manifest = root.join("package.json");
    let package = child.join("package.json");
    let public = root.join("package-lock.json");
    let manifest = json!({"name":"app","version":"1.0.0","dependencies":{"dep":"^1.0.0"}});
    let live = json!({"name":"dep","version":"1.1.0","description":"Live manifest","contributors":[{"name":"Local"}]});
    let root_bytes = serde_json::to_vec(&manifest).unwrap();
    let live_bytes = serde_json::to_vec(&live).unwrap();
    let lock_bytes = serde_json::to_vec(&json!({"name":"app","version":"1.0.0","lockfileVersion":3,
        "requires":true,"packages":{"":manifest,"node_modules/dep":{"version":"1.1.0",
        "resolved":"https://registry.npmjs.org/dep/-/dep-1.1.0.tgz",
        "integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="}}})).unwrap();
    fs::write(&root_manifest, &root_bytes).unwrap();
    fs::write(&package, &live_bytes).unwrap();
    fs::write(&public, &lock_bytes).unwrap();
    let output = listing(&root, Command::new(env!("CARGO_BIN_EXE_mod")));
    let dep = &output["dependencies"]["dep"];
    assert_eq!(dep["description"], live["description"]);
    assert_eq!(dep["contributors"], live["contributors"]);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(fs::canonicalize(oracle).unwrap());
        assert_eq!(output, listing(&root, npm));
    }
    assert_eq!(fs::read(root_manifest).unwrap(), root_bytes);
    assert_eq!(fs::read(package).unwrap(), live_bytes);
    assert_eq!(fs::read(public).unwrap(), lock_bytes);
    assert!(!modules.join(".package-lock.json").exists());
}

/// A hidden layout may be accepted even when an installed manifest supplies
/// no source fields and its lock row has a malformed string. That must not
/// extend the new display-only selection beyond parsed SRI and the configured
/// registry URI. No claim of content authentication is made.
#[test]
fn hidden_listing_projection_requires_parsed_pin_and_registry_origin() {
    for state in [
        "malformed-sri",
        "query",
        "foreign-origin",
        "outside-prefix",
        "configured-origin",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let modules = root.join("node_modules");
        let child = modules.join("dep");
        fs::create_dir_all(&child).unwrap();
        let root_manifest = root.join("package.json");
        let package = child.join("package.json");
        let hidden = modules.join(".package-lock.json");
        let root_bytes = br#"{"name":"app","version":"1.0.0","dependencies":{"dep":"1.0.0"}}"#;
        let live = json!({"name":"dep","version":"1.0.0","description":"Live manifest","contributors":[{"name":"Local"}]});
        let live_bytes = serde_json::to_vec(&live).unwrap();
        fs::write(&root_manifest, root_bytes).unwrap();
        fs::write(&package, &live_bytes).unwrap();
        let mut row = json!({"version":"1.0.0","license":"MIT",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz",
            "integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="});
        let settings = match state {
            "malformed-sri" => {
                row["integrity"] = json!("invalid-sri");
                ""
            }
            "query" => {
                row["resolved"] =
                    json!("https://registry.npmjs.org/dep/-/dep-1.0.0.tgz?marker=fixture");
                ""
            }
            "foreign-origin" => {
                row["resolved"] = json!("https://packages.example.invalid/dep/-/dep-1.0.0.tgz");
                ""
            }
            "outside-prefix" => {
                row["resolved"] =
                    json!("https://packages.example.invalid/other/dep/-/dep-1.0.0.tgz");
                "registry=https://packages.example.invalid/team/
"
            }
            "configured-origin" => {
                row["resolved"] =
                    json!("https://packages.example.invalid/team/dep/-/dep-1.0.0.tgz");
                "registry=https://packages.example.invalid/team/
"
            }
            _ => unreachable!(),
        };
        fs::write(root.join(".npmrc"), settings).unwrap();
        let bytes = serde_json::to_vec(&json!({"name":"app","version":"1.0.0","lockfileVersion":3,
            "requires":true,"packages":{"node_modules/dep":row}}))
        .unwrap();
        fs::write(&hidden, &bytes).unwrap();
        let stamp = SystemTime::UNIX_EPOCH
            + Duration::from_secs(
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    + 10,
            );
        fs::File::options()
            .write(true)
            .open(&hidden)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        let output = listing(&root, Command::new(env!("CARGO_BIN_EXE_mod")));
        let dep = &output["dependencies"]["dep"];
        if state == "configured-origin" {
            assert!(dep.get("description").is_none(), "{state}: {dep}");
            assert!(dep.get("contributors").is_none(), "{state}: {dep}");
            assert_eq!(dep["license"], "MIT");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                assert_eq!(output, listing(&root, npm), "{state}");
            }
        } else {
            assert_eq!(dep["description"], live["description"], "{state}: {dep}");
            assert_eq!(dep["contributors"], live["contributors"], "{state}: {dep}");
        }
        // Inspection never authenticates the archive or alters the existing
        // lock source data. Only selection of long display metadata changes.
        assert_eq!(fs::read(&root_manifest).unwrap(), root_bytes);
        assert_eq!(fs::read(&package).unwrap(), live_bytes);
        assert_eq!(fs::read(&hidden).unwrap(), bytes);
        assert_eq!(fs::read_to_string(root.join(".npmrc")).unwrap(), settings);
        assert_eq!(hidden.metadata().unwrap().modified().unwrap(), stamp);
    }
}

/// On a stale or absent standard hidden cache, the public lock decorates
/// Node.integrity for resolution, not the live manifest enumerated by ls.
#[test]
fn public_lock_integrity_is_not_an_enumerable_live_manifest_field() {
    let pin = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
    for stale in [false, true] {
        for original in [
            None,
            Some(json!(pin)),
            Some(Value::Null),
            Some(json!(false)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let modules = root.join("node_modules");
            let child = modules.join("dep");
            fs::create_dir_all(&child).unwrap();
            let root_manifest = root.join("package.json");
            let package = child.join("package.json");
            let public = root.join("package-lock.json");
            let hidden = modules.join(".package-lock.json");
            let manifest = json!({"name":"app","version":"1.0.0","dependencies":{"dep":"1.0.0"}});
            let mut live = json!({"name":"dep","version":"1.0.0","description":"Live manifest","contributors":[{"name":"Local"}]});
            if let Some(value) = &original {
                live["integrity"] = value.clone();
            }
            let row = json!({"version":"1.0.0","resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz","integrity":pin});
            let root_bytes = serde_json::to_vec(&manifest).unwrap();
            let live_bytes = serde_json::to_vec(&live).unwrap();
            let lock_bytes=serde_json::to_vec(&json!({"name":"app","version":"1.0.0",
                "lockfileVersion":3,"requires":true,"packages":{"":manifest,"node_modules/dep":row}})).unwrap();
            let hidden_bytes = serde_json::to_vec(&json!({"name":"app","version":"1.0.0",
                "lockfileVersion":3,"requires":true,"packages":{"node_modules/dep":row}}))
            .unwrap();
            fs::write(&root_manifest, &root_bytes).unwrap();
            fs::write(&package, &live_bytes).unwrap();
            fs::write(&public, &lock_bytes).unwrap();
            let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
            if stale {
                fs::write(&hidden, &hidden_bytes).unwrap();
                fs::File::options()
                    .write(true)
                    .open(&hidden)
                    .unwrap()
                    .set_modified(stamp)
                    .unwrap();
            }
            let output = listing(&root, Command::new(env!("CARGO_BIN_EXE_mod")));
            let dep = &output["dependencies"]["dep"];
            assert_eq!(
                dep.get("integrity"),
                original.as_ref(),
                "stale={stale}: {dep}"
            );
            assert_eq!(dep["description"], live["description"]);
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                assert_eq!(
                    output,
                    listing(&root, npm),
                    "stale={stale} integrity={original:?}"
                );
            }
            assert_eq!(fs::read(&root_manifest).unwrap(), root_bytes);
            assert_eq!(fs::read(&package).unwrap(), live_bytes);
            assert_eq!(fs::read(&public).unwrap(), lock_bytes);
            if stale {
                assert_eq!(fs::read(&hidden).unwrap(), hidden_bytes);
                assert_eq!(hidden.metadata().unwrap().modified().unwrap(), stamp);
            } else {
                assert!(!hidden.exists());
            }
        }
    }
}

/// Reduced fixture for the real lowdb 6a6a4398 public lock (v2 with both
/// packages and dependencies) and its v3 hidden cache. The root header and
/// undici-types row use the pinned inputs; the rest of the graph is reduced
/// to one ordinary dev dependency. Never treat this as whole-project parity.
#[test]
fn modern_v2_public_packages_table_and_v3_hidden_listing() {
    let pin = "sha512-KTDyRTYX8sWmKXAikPHHSyc63CRPETMctyjKFupcC6OBLXT3xsN0e9aF7m+mIXutFWpUXuedtowG7iLOzp0kQg==";
    for (state, origin) in [
        ("valid", "registry"),
        ("stale", "registry"),
        ("missing", "registry"),
        ("stale", "foreign"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let modules = root.join("node_modules");
        let child = modules.join("undici-types");
        fs::create_dir_all(&child).unwrap();
        let root_manifest = root.join("package.json");
        let package = child.join("package.json");
        let public = root.join("package-lock.json");
        let hidden = modules.join(".package-lock.json");
        let manifest = json!({"name":"lowdb","version":"8.0.3",
            "devDependencies":{"undici-types":"^8.9.0"}});
        let live = json!({"name":"undici-types","version":"8.9.0","license":"MIT",
            "contributors":[{"name":"Local"}]});
        let url = if origin == "registry" {
            "https://registry.npmjs.org/undici-types/-/undici-types-8.9.0.tgz"
        } else {
            "https://packages.example.invalid/undici-types/-/undici-types-8.9.0.tgz"
        };
        let row = json!({"version":"8.9.0","resolved":url,"integrity":pin,
            "dev":true,"license":"MIT"});
        let old_row = json!({"version":"8.9.0","resolved":url,"integrity":pin,"dev":true});
        let root_bytes = serde_json::to_vec(&manifest).unwrap();
        let live_bytes = serde_json::to_vec(&live).unwrap();
        let lock_bytes = serde_json::to_vec(&json!({"name":"lowdb","version":"8.0.3",
            "lockfileVersion":2,"requires":true,
            "packages":{"":manifest,"node_modules/undici-types":row},
            "dependencies":{"undici-types":old_row}}))
        .unwrap();
        let hidden_bytes = serde_json::to_vec(&json!({"name":"lowdb","version":"8.0.3",
            "lockfileVersion":3,"requires":true,
            "packages":{"node_modules/undici-types":row}}))
        .unwrap();
        fs::write(&root_manifest, &root_bytes).unwrap();
        fs::write(&package, &live_bytes).unwrap();
        fs::write(&public, &lock_bytes).unwrap();
        let stamp = if state == "valid" {
            SystemTime::UNIX_EPOCH
                + Duration::from_secs(
                    SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                        + 10,
                )
        } else {
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000)
        };
        if state != "missing" {
            fs::write(&hidden, &hidden_bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&hidden)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
        }
        let output = listing(&root, Command::new(env!("CARGO_BIN_EXE_mod")));
        let dep = &output["dependencies"]["undici-types"];
        assert_eq!(dep["resolved"], url, "{state}, {origin}");
        if state == "valid" {
            assert_eq!(dep["integrity"], pin, "{state}");
            assert!(dep.get("contributors").is_none(), "{state}: {dep}");
        } else {
            assert_eq!(dep["contributors"], live["contributors"], "{state}");
            if origin == "registry" {
                assert!(dep.get("integrity").is_none(), "{state}: {dep}");
            } else {
                // Preserve the previous conservative foreign-origin display;
                // a matching registry is still required to restore originals.
                assert_eq!(dep["integrity"], pin, "{state}, {origin}");
            }
        }
        if origin == "registry" {
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                assert_eq!(output, listing(&root, npm), "{state}");
            }
        }
        assert_eq!(fs::read(&root_manifest).unwrap(), root_bytes);
        assert_eq!(fs::read(&package).unwrap(), live_bytes);
        assert_eq!(fs::read(&public).unwrap(), lock_bytes);
        if state == "missing" {
            assert!(!hidden.exists());
        } else {
            assert_eq!(fs::read(&hidden).unwrap(), hidden_bytes);
            assert_eq!(hidden.metadata().unwrap().modified().unwrap(), stamp);
        }
    }
}
