//! A fresh npm install can save only registry metadata for a wholly omitted project.
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::json;
use std::{cell::Cell, fs};

#[test]
fn frozen_omission_never_extracts_a_missing_root_registry_bundle() {
    let registry = "https://registry.npmjs.org/";
    let sri = modpkg_ssri::from_data(b"unused test archive", "sha512")
        .unwrap()
        .to_string();
    for (field, flag) in [
        ("devDependencies", "dev"),
        ("optionalDependencies", "optional"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = json!({"name":"root","version":"1.0.0",(field):{"outer":"1"}});
        let entry = |name: &str| {
            let mut value = json!({"version":"1.0.0","resolved":format!("{registry}{name}/-/{name}-1.0.0.tgz"),"integrity":sri});
            value[flag] = true.into();
            value
        };
        let mut outer = entry("outer");
        outer["dependencies"] = json!({"b":"1","c":"1"});
        outer["bundleDependencies"] = json!(["b"]);
        let mut c = entry("c");
        c["optionalDependencies"] = json!({"b":"1"});
        let b = entry("b");
        let lock = json!({"name":"root","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":root,"node_modules/outer":outer,"node_modules/b":b,"node_modules/c":c}});
        let lockpath = temp.path().join("package-lock.json");
        fs::write(temp.path().join("package.json"), root.to_string()).unwrap();
        let source = lock.to_string();
        fs::write(&lockpath, &source).unwrap();
        let arb = Arborist::new(temp.path()).with_frozen_omission_registry(registry);
        let options = ReifyOptions {
            omit: Flags {
                dev: flag == "dev",
                optional: flag == "optional",
                ..Default::default()
            },
            ignore_scripts: true,
            ..Default::default()
        };
        let count = Cell::new(0);
        let tree = arb
            .reify_with_options(options, |_, _| {
                count.set(count.get() + 1);
                Ok(())
            })
            .unwrap();
        assert_eq!(count.get(), 0);
        assert!(tree.inventory.get("node_modules/outer").is_none());
        assert!(!temp.path().join("node_modules/outer").exists());
        assert_eq!(fs::read_to_string(&lockpath).unwrap(), source);
        // With no matching omit this is not a complete, materializable lock.
        assert_eq!(arb.frozen_tree().unwrap_err().code, "EINVALIDBUNDLE");
        // The materializing path must see the authenticated provider before
        // resolving its archive-owned child; failed transport never stages it.
        let full = ReifyOptions {
            ignore_scripts: true,
            ..Default::default()
        };
        let attempts = Cell::new(0);
        let error = arb
            .reify_with_options(full, |n, _| {
                assert_eq!(n.name, "outer");
                attempts.set(attempts.get() + 1);
                Err(modpkg_arborist::Error::new(
                    "EOFFLINE",
                    "ordinary test archive is unavailable",
                ))
            })
            .unwrap_err();
        assert_eq!(error.code, "EOFFLINE");
        assert_eq!(attempts.get(), 1);
        assert!(!temp.path().join("node_modules/outer").exists());
        assert_eq!(fs::read_to_string(&lockpath).unwrap(), source);
        let missing = Cell::new(0);
        let unavailable = arb.reify_with_options(full, |node, _| {
            assert_eq!(node.name, "outer");
            missing.set(missing.get() + 1);
            Err(modpkg_arborist::Error::missing_registry_archive(
                "outer: E404: registry request failed",
            ))
        });
        assert_eq!(missing.get(), 1);
        if flag == "optional" {
            assert_eq!(unavailable.unwrap().inventory.iter().len(), 1);
            let hidden: serde_json::Value = serde_json::from_slice(
                &fs::read(temp.path().join("node_modules/.package-lock.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(hidden["packages"], json!({}));
        } else {
            assert_eq!(unavailable.unwrap_err().code, "EFETCH");
        }
        assert_eq!(fs::read_to_string(&lockpath).unwrap(), source);
        for code in ["EFETCH", "EINTEGRITY"] {
            // Never infer the response type from a user-facing string.
            let error = arb
                .reify_with_options(full, |_, _| {
                    Err(modpkg_arborist::Error::new(
                        code,
                        "outer: E404: registry request failed",
                    ))
                })
                .unwrap_err();
            assert_eq!(error.code, code);
        }
        let restored = arb
            .reify_with_options(full, |n, dest| {
                let mut pkg = json!({"name":n.name,"version":"1.0.0"});
                if n.name == "outer" {
                    pkg["dependencies"] = json!({"b":"1","c":"1"});
                    pkg["bundleDependencies"] = json!(["b"]);
                    let child = dest.join("node_modules/b");
                    fs::create_dir_all(&child).unwrap();
                    fs::write(
                        child.join("package.json"),
                        r#"{"name":"b","version":"1.0.0","archiveMarker":true}"#,
                    )
                    .unwrap();
                } else if n.name == "c" {
                    pkg["optionalDependencies"] = json!({"b":"1"});
                }
                fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
        let archived = "node_modules/outer/node_modules/b";
        assert_eq!(
            restored
                .inventory
                .get("node_modules/outer")
                .unwrap()
                .edges_out["b"]
                .to
                .as_deref(),
            Some(archived)
        );
        assert_eq!(
            restored.inventory.get("node_modules/c").unwrap().edges_out["b"]
                .to
                .as_deref(),
            Some("node_modules/b")
        );
        let flags = restored.calc_dep_flags(Flags::default())["node_modules/b"];
        assert_eq!(
            (flags.dev, flags.optional),
            (flag == "dev", flag == "optional")
        );
        assert!(restored.is_archive_member(restored.inventory.get(archived).unwrap()));
        let payload = fs::read_to_string(temp.path().join(archived).join("package.json")).unwrap();
        assert!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap()["archiveMarker"] == true
        );
        assert_eq!(fs::read_to_string(&lockpath).unwrap(), source);
        // A separate ordinary local mirror cannot identify this registry pin.
        let other =
            Arborist::new(temp.path()).with_frozen_omission_registry("https://mirror.example.org/");
        assert_eq!(
            other.frozen_tree_with_options(options).unwrap_err().code,
            "EINVALIDBUNDLE"
        );
        let no_extract = |_: &modpkg_arborist::Node, _: &std::path::Path| {
            panic!("An unrecognized carrier must fail before requesting an archive")
        };
        assert_eq!(
            other.reify_with_options(full, no_extract).unwrap_err().code,
            "EINVALIDBUNDLE"
        );
        let mut partial = lock.clone();
        partial["packages"]["node_modules/outer"]["dependencies"]["x"] = "1".into();
        partial["packages"]["node_modules/outer"]["bundleDependencies"] = json!(["x", "b"]);
        partial["packages"]["node_modules/outer/node_modules/x"] =
            json!({"version":"1.0.0","inBundle":true,(flag):true});
        fs::write(&lockpath, partial.to_string()).unwrap();
        assert_eq!(
            arb.frozen_tree_with_options(options).unwrap_err().code,
            "EINVALIDBUNDLE"
        );
        assert_eq!(
            arb.reify_with_options(full, no_extract).unwrap_err().code,
            "EINVALIDBUNDLE"
        );
    }
}
