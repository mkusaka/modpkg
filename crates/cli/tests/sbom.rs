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

#[test]
fn frozen_cyclonedx_scope_uses_trusted_lock_flags_not_just_graph_membership() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = json!({
        "name":"root", "version":"1.0.0", "dependencies":{"prod":"1.0.0","shared":"1.0.0"},
        "devDependencies":{"dev-only":"1.0.0"}, "optionalDependencies":{"opt":"1.0.0"}
    });
    let mut entries = json!({"": pkg.clone()});
    for (name, deps, flags) in [
        ("prod", json!({}), json!({})),
        ("shared", json!({}), json!({})),
        (
            "dev-only",
            json!({"shared":"1.0.0","mixed":"1.0.0"}),
            json!({"dev":true}),
        ),
        ("opt", json!({"mixed":"1.0.0"}), json!({"optional":true})),
        ("mixed", json!({}), json!({"devOptional":true})),
    ] {
        let dir = format!("node_modules/{name}");
        let manifest = json!({"name":name, "version":"1.0.0", "dependencies":deps});
        write(root, &dir, manifest.clone());
        let mut locked = manifest;
        locked
            .as_object_mut()
            .unwrap()
            .extend(flags.as_object().unwrap().clone());
        entries[dir] = locked;
    }
    write(root, "", pkg.clone());
    std::fs::write(
        root.join("package-lock.json"),
        json!({
            "name":"root","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":entries
        })
        .to_string(),
    )
    .unwrap();
    for (mode, dev_scope) in [
        ("frozen", "optional"),
        ("stale", "required"),
        ("actual", "required"),
    ] {
        if mode == "stale" {
            pkg["devDependencies"]["dev-only"] = "^1.0.0".into();
            write(root, "", pkg.clone());
        }
        let mut args = vec!["--sbom-format=cyclonedx"];
        if mode != "actual" {
            args.push("--package-lock-only");
        }
        let bom = report(root, &args);
        let components = bom["components"].as_array().unwrap();
        assert_eq!(components.len(), 5);
        for (name, scope) in [
            ("dev-only", dev_scope),
            ("opt", "optional"),
            ("mixed", "optional"),
            ("shared", "required"),
            ("prod", "required"),
        ] {
            let pkg = components.iter().find(|x| x["name"] == name).unwrap();
            assert_eq!(pkg["scope"], scope, "{mode}: {name}");
        }
    }
}

#[test]
fn offline_boolean_options_do_not_change_local_sbom_graphs_or_lock_errors() {
    let tmp = fixture();
    let root = tmp.path();
    for flags in [
        vec!["--offline"],
        vec!["--offline=true"],
        vec!["--offline", "false"],
        vec!["--no-offline"],
        vec!["--no-offline=false"],
    ] {
        for format in ["spdx", "cyclonedx"] {
            let fmt = format!("--sbom-format={format}");
            let mut args = vec![fmt.as_str()];
            args.extend(flags.clone());
            let actual = report(root, &args);
            let expected = report(root, &[&fmt]);
            for field in if format == "spdx" {
                ["packages", "relationships"]
            } else {
                ["components", "dependencies"]
            } {
                assert_eq!(actual[field], expected[field], "{format}: {flags:?}");
            }
            args.push("--package-lock-only");
            let error = invoke(root, &args, false);
            assert!(
                error.contains("A package-lock.json file is required in package-lock-only mode"),
                "{error}"
            );
        }
    }
}

#[test]
fn spdx_relationships_keep_physical_sources_but_collapse_duplicate_alias_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","version":"1.0.0",
                    "dependencies":{"a":"1.0.0","b":"1.0.0","c":"1.0.0","leaf":"1.0.0"}});
    write(root, "", pkg.clone());
    let mut entries = json!({"":pkg,"node_modules/leaf":{"name":"leaf","version":"1.0.0"}});
    for name in ["a", "b", "c"] {
        let parent = format!("node_modules/{name}");
        let owner = format!("{parent}/node_modules/owner");
        entries[parent] = json!({"name":name,"version":"1.0.0","dependencies":{"owner":"1.0.0"}});
        let mut deps = json!({"leaf":"*"});
        if name == "a" {
            deps["leaf-alias"] = "npm:leaf@1.0.0".into();
            entries[format!("{owner}/node_modules/leaf-alias")] =
                json!({"name":"leaf","version":"1.0.0"});
        }
        if name == "c" {
            entries[format!("{owner}/node_modules/leaf")] =
                json!({"name":"leaf","version":"2.0.0"});
        }
        entries[owner] = json!({"name":"owner","version":"1.0.0","dependencies":deps});
    }
    std::fs::write(
        root.join("package-lock.json"),
        json!({
            "name":"root","version":"1.0.0","lockfileVersion":3,"packages":entries
        })
        .to_string(),
    )
    .unwrap();
    let bom = report(root, &["--sbom-format=spdx", "--package-lock-only"]);
    let packages = bom["packages"].as_array().unwrap();
    assert_eq!(packages.iter().filter(|p| p["name"] == "owner").count(), 1);
    let rels = bom["relationships"].as_array().unwrap();
    let from_owner = rels
        .iter()
        .filter(|r| r["relatedSpdxElement"] == "SPDXRef-Package-owner-1.0.0")
        .map(|r| {
            (
                r["spdxElementId"].as_str().unwrap(),
                r["relationshipType"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        from_owner,
        [
            ("SPDXRef-Package-leaf-1.0.0", "DEPENDENCY_OF"),
            ("SPDXRef-Package-leaf-1.0.0", "DEPENDENCY_OF"),
            ("SPDXRef-Package-leaf-2.0.0", "DEPENDENCY_OF"),
        ]
    );
}

#[test]
fn known_shared_config_options_keep_sbom_graph_and_tree_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":"app", "version":"1.0.0", "dependencies":{"leaf":"*"},
        "scripts":{"postinstall":"node -e \"require('fs').writeFileSync('unexpected-sbom-hook','yes')\""}
    });
    write(root, "", pkg.clone());
    write(
        root,
        "node_modules/leaf",
        json!({"name":"leaf","version":"2.0.0"}),
    );
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg, "node_modules/leaf":{"version":"1.0.0"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let inputs: Vec<_> = [
        "package.json",
        "package-lock.json",
        "node_modules/leaf/package.json",
    ]
    .into_iter()
    .map(|name| (name, fs::read(root.join(name)).unwrap()))
    .collect();
    let cases: &[&[&str]] = &[
        &["--ignore-scripts"],
        &["--ignore-scripts=true"],
        &["--no-ignore-scripts"],
        &["--no-ignore-scripts=false"],
        &["--ignore-scripts", "false"],
        &["--audit"],
        &["--no-audit"],
        &["--audit=false"],
        &["--no-audit", "false"],
        &["--fund"],
        &["--no-fund"],
        &["--fund=false"],
        &["--no-fund", "false"],
        &["--loglevel=error"],
        &["--loglevel", "error"],
        &["--loglevel=silent"],
        &[
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--loglevel=error",
        ],
    ];
    for format in ["spdx", "cyclonedx"] {
        let fmt = format!("--sbom-format={format}");
        let fields = if format == "spdx" {
            ["packages", "relationships"]
        } else {
            ["components", "dependencies"]
        };
        for frozen in [false, true] {
            let mut args = vec![fmt.as_str()];
            if frozen {
                args.push("--package-lock-only");
            }
            let baseline = report(root, &args);
            let expected_version = if frozen { "1.0.0" } else { "2.0.0" };
            if format == "spdx" {
                assert_eq!(baseline["packages"][1]["versionInfo"], expected_version);
            } else {
                assert_eq!(baseline["components"][0]["version"], expected_version);
            }
            for flags in cases {
                let mut selected = args.clone();
                selected.extend_from_slice(flags);
                let actual = report(root, &selected);
                for field in fields {
                    assert_eq!(
                        actual[field], baseline[field],
                        "{format}: {frozen}: {flags:?}"
                    );
                }
                if format == "cyclonedx" {
                    assert_eq!(
                        actual["metadata"]["component"],
                        baseline["metadata"]["component"]
                    );
                    assert_eq!(
                        actual["metadata"]["lifecycles"],
                        baseline["metadata"]["lifecycles"]
                    );
                }
            }
        }
    }
    for (name, expected) in inputs {
        assert_eq!(fs::read(root.join(name)).unwrap(), expected, "{name}");
    }
    assert!(!root.join("unexpected-sbom-hook").exists());
}

#[test]
fn shared_sbom_options_do_not_bypass_invalid_inputs_or_lock_requirement() {
    let tmp = fixture();
    let root = tmp.path();
    let fmt = "--sbom-format=cyclonedx";
    let missing = invoke(
        root,
        &[
            fmt,
            "--package-lock-only",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--loglevel=error",
        ],
        false,
    );
    assert!(
        missing.contains("A package-lock.json file is required"),
        "{missing}"
    );
    for flag in [
        "--ignore-scripts=invalid",
        "--audit=invalid",
        "--fund=invalid",
    ] {
        let error = invoke(root, &[fmt, flag], false);
        assert!(
            error.contains("expected a boolean config value"),
            "{flag}: {error}"
        );
    }
    let invalid = invoke(root, &[fmt, "--loglevel=invalid"], false);
    assert!(invalid.contains("expected a valid loglevel"), "{invalid}");
    for flags in [
        &["--loglevel"][..],
        &["--loglevel", "--no-fund"],
        &["--ignore-scripts", "invalid"],
        &["--no-audit", "invalid"],
        &["--fund", "invalid"],
        &["--unknown-sbom-option"],
        &["--dangerously-allow-all-scripts"],
        &["--", "--ignore-scripts"],
    ] {
        let mut args = vec![fmt];
        args.extend_from_slice(flags);
        let error = invoke(root, &args, false);
        assert!(!error.is_empty(), "{flags:?}");
    }
    assert!(!root.join("package-lock.json").exists());
}
