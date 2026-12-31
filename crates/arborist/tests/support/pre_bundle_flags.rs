//! npm classifies fresh hoisted providers before transplanting bundled children.
use modpkg_arborist::{Arborist, Edge, Error, Flags, Node};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn fetch(edge: &Edge, required: bool, bundled: bool, consumer_range: &str) -> Result<Value, Error> {
    let n = &edge.name;
    let version = if n == "b" && edge.spec == "2" {
        "2.0.0"
    } else {
        "1.0.0"
    };
    let mut p = json!({"name":n,"version":version,"resolved":format!("https://registry.npmjs.org/{n}/-/{n}-{version}.tgz")});
    match n.as_str() {
        "outer" => {
            p["dependencies"] = json!({"c":"1"});
            if required {
                p["dependencies"]["b"] = "1".into();
            } else {
                p["optionalDependencies"] = json!({"b":"1"});
            }
            if bundled {
                p["bundleDependencies"] = json!(["b"]);
            }
        }
        "c" => p["optionalDependencies"] = json!({"b":consumer_range}),
        "b" => {}
        _ => unreachable!(),
    }
    Ok(p)
}

fn unpack(node: &Node, dest: &Path) -> Result<(), Error> {
    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
    if node.name == "outer" && node.bundles("b") {
        let dir = dest.join("node_modules/b");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"name":"b","version":"1.0.0","archiveMarker":true}"#,
        )
        .unwrap();
    }
    Ok(())
}

#[test]
fn only_fresh_hoisted_flags_remember_the_original_bundle_edge() {
    let path = tempfile::tempdir().unwrap();
    let arb = Arborist::new(path.path());
    let omit = Flags {
        optional: true,
        ..Flags::default()
    };
    for (
        root_deps,
        required,
        bundled,
        consumer_range,
        fresh_optional,
        fresh_dev,
        locked_optional,
    ) in [
        ("dependencies", true, true, "1", false, false, true),
        ("dependencies", true, true, "2", false, false, true),
        ("devDependencies", true, true, "1", false, true, true),
        ("optionalDependencies", true, true, "1", true, false, true),
        ("dependencies", false, true, "1", true, false, true),
        ("dependencies", true, false, "1", false, false, false),
    ] {
        let root = json!({"name":"root","version":"1.0.0",(root_deps):{"outer":"1"}});
        let fresh = arb
            .build_ideal_tree_with_bundles(
                root.clone(),
                None,
                &[],
                |e| fetch(e, required, bundled, consumer_range),
                unpack,
            )
            .unwrap();
        let loc = "node_modules/b";
        assert_eq!(
            fresh.inventory.get(loc).unwrap().version(),
            if consumer_range == "2" {
                "2.0.0"
            } else {
                "1.0.0"
            }
        );
        let flags = fresh.calc_dep_flags(Flags::default())[loc];
        assert_eq!(
            (flags.optional, flags.dev),
            (fresh_optional, fresh_dev),
            "{root_deps} required={required} bundled={bundled}"
        );
        assert_eq!(fresh.should_omit_at(loc, flags, omit), fresh_optional);
        if bundled {
            let archive = "node_modules/outer/node_modules/b";
            assert!(fresh.is_archive_member(fresh.inventory.get(archive).unwrap()));
            assert_eq!(
                fresh.inventory.get("node_modules/outer").unwrap().edges_out["b"]
                    .to
                    .as_deref(),
                Some(archive)
            );
            assert_eq!(
                fresh.inventory.get("node_modules/c").unwrap().edges_out["b"]
                    .to
                    .as_deref(),
                Some(loc)
            );
        }
        let replay = arb
            .build_ideal_tree_with_bundles(
                root,
                Some(&fresh),
                &[],
                |e| fetch(e, required, bundled, consumer_range),
                unpack,
            )
            .unwrap();
        let flags = replay.calc_dep_flags(Flags::default())[loc];
        assert_eq!(
            flags.optional, locked_optional,
            "a replay recalculates flags only from current edges"
        );
    }
}
