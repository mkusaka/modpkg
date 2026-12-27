//! Differential cases against npm/cli 7acc377, ci versus install.
use modpkg_arborist::Arborist;
use serde_json::{json, Value};
use std::fs;

#[test]
fn frozen_header_is_independent_of_root_metadata() {
    for header in [
        json!({}),
        json!({"name":"old","version":"3.0.0"}),
        json!({"name":"same"}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let manifest = json!({"name":"same","version":"1.0.0","dependencies":{"a":"1.0.0"}});
        let mut lock = header.clone();
        lock["lockfileVersion"] = json!(3);
        lock["packages"] = json!({"":manifest,"node_modules/a":{
            "version":"1.0.0","resolved":"https://example.invalid/a.tgz","integrity":"sha512-fixture"
        }});
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let arb = Arborist::new(root);
        let tree = arb
            .reify(|_, dest| {
                fs::write(
                    dest.join("package.json"),
                    r#"{"name":"a","version":"1.0.0"}"#,
                )
                .unwrap();
                Ok(())
            })
            .unwrap();
        let hidden: Value = serde_json::from_slice(
            &fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
        for field in ["name", "version"] {
            assert_eq!(hidden.get(field), header.get(field));
            assert_eq!(tree.lockfile_v3().unwrap()[field], manifest[field]);
        }
    }
}
