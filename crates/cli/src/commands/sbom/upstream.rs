use super::*;
use modpkg_arborist::Shrinkwrap;

// npm/cli test/lib/utils/sbom-{cyclonedx,spdx}.js, with fixed time and serial.
// Keep the producer identity of the native CLI in every report.
#[test]
fn upstream_cyclonedx() {
    let _ = check(false);
}
#[test]
fn upstream_spdx() {
    let _ = check(true);
}
fn check(is_spdx: bool) -> Vec<Value> {
    let mut rendered = Vec::new();
    let cases: Value = serde_json::from_str(if is_spdx {
        include_str!("../../../tests/fixtures/spdx.json")
    } else {
        include_str!("../../../tests/fixtures/cyclonedx.json")
    })
    .unwrap();
    let mut failures = vec![];
    for case in cases.as_array().unwrap() {
        let data = &case["data"];
        let nodes = data["nodes"].as_array().unwrap();
        // The upstream utility tests use the raw Git URL. At the command
        // boundary we separately remove URL credentials and query strings.
        if case["name"] == "git url with special chars is encoded into the vcs_url qualifier" {
            let purl = package_url("pkg:npm/root@1.0.0".into(), nodes[0]["resolved"].as_str());
            let expected = if is_spdx {
                &case["expected"]["packages"][0]["externalRefs"][0]["referenceLocator"]
            } else {
                &case["expected"]["metadata"]["component"]["purl"]
            };
            assert_eq!(purl, expected.as_str().unwrap());
            assert!(!purl.split_once("vcs_url=").unwrap().1.contains(['#', '&']));
            continue;
        }
        let mut packages = json!({});
        for node in nodes {
            if node["isLink"] == true && node["isRoot"] != true {
                continue;
            }
            let mut pkg = node["package"].clone();
            pkg["name"] = node["packageName"].clone();
            pkg["version"] = node["version"].clone();
            for key in ["resolved", "integrity", "inBundle"] {
                if !node[key].is_null() {
                    pkg[key] = node[key].clone()
                }
            }
            for (i, edge) in node["edgesOut"].as_array().unwrap().iter().enumerate() {
                let Some(name) = edge["to"]["packageName"].as_str() else {
                    continue;
                };
                if !nodes.iter().any(|n| n["packageName"] == name) {
                    continue;
                }
                let field = match edge["type"].as_str() {
                    Some("peer") => "peerDependencies",
                    Some("dev") => "devDependencies",
                    Some("optional") => "optionalDependencies",
                    _ => "dependencies",
                };
                if pkg[field][name].is_null() {
                    pkg[field][name] = "*".into()
                } else {
                    let alias = format!("zz-alias-{i}");
                    pkg[field][&alias] = format!("npm:{name}@*").into();
                    packages[format!("node_modules/{alias}")] =
                        json!({"name":name,"version":edge["to"]["version"]});
                }
            }
            let path = nodes
                .iter()
                .find(|n| n["isLink"] == true && n["packageName"] == node["packageName"])
                .unwrap_or(node);
            packages[path["location"].as_str().unwrap()] = pkg;
        }
        let tree = Arborist::load_from_shrinkwrap(
            Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap(),
            None,
        )
        .unwrap();
        let mut report = collect(
            &tree,
            Flags::default(),
            None,
            false,
            data["packageType"]
                .as_str()
                .unwrap_or(if is_spdx { "" } else { "library" })
                .to_owned(),
            data["packageLockOnly"] == true,
        )
        .unwrap();
        // The utility receives ordered edges, independent of the CLI's
        // order when it builds a tree from dependency sections.
        let root = &nodes[0];
        let ordered = root["edgesOut"].as_array().unwrap();
        report.edges[0].sort_by_key(|(idx, _)| {
            ordered
                .iter()
                .position(|edge| {
                    edge["to"]["packageName"] == report.items[*idx].node.package_name()
                })
                .unwrap_or(usize::MAX)
        });
        report.items[0].flags = Flags {
            dev: root["dev"] == true,
            optional: root["optional"] == true,
            extraneous: root["extraneous"] == true,
            ..Flags::default()
        };
        report.uuid = "00000000-0000-0000-0000-000000000000".into();
        report.timestamp = "2020-01-01T00:00:00.000Z".into();
        let mut expected = case["expected"].clone();
        let actual = if is_spdx {
            expected["creationInfo"]["creators"] =
                json!([format!("Tool: modpkg/cli-{}", env!("CARGO_PKG_VERSION"))]);
            spdx::output(&report)
        } else {
            expected["metadata"]["tools"] =
                json!([{"vendor":"modpkg","name":"cli","version":env!("CARGO_PKG_VERSION")}]);
            cyclonedx::output(&report)
        };
        if actual != expected {
            failures.push(format!("{} {actual} vs {expected}", case["line"]));
        }
        rendered.push(actual);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    rendered
}

// The ordinary Rust suite checks the root requirements on every rendered
// document. Linux CI additionally resolves the full npm schemas locally.
#[test]
fn schema_validation_cyclonedx() {
    let docs = check(false);
    assert_eq!(docs.len(), 26);
    for doc in &docs {
        assert_eq!(doc["bomFormat"], "CycloneDX");
        assert_eq!(doc["specVersion"], "1.5");
    }
    validate_schema("cyclonedx", &docs);
}

#[test]
fn schema_validation_spdx() {
    let docs = check(true);
    assert_eq!(docs.len(), 16);
    for doc in &docs {
        assert_eq!(doc["SPDXID"], "SPDXRef-DOCUMENT");
        assert_eq!(doc["dataLicense"], "CC0-1.0");
        assert_eq!(doc["spdxVersion"], "SPDX-2.3");
        assert!(doc["creationInfo"]["created"].is_string());
        assert!(doc["name"].is_string());
    }
    validate_schema("spdx", &docs);
}

fn validate_schema(format: &str, documents: &[Value]) {
    use std::process::{Command, Stdio};

    let Some(reference) = std::env::var_os("MODPKG_SBOM_REFERENCE") else {
        return;
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/test-ports-sbom.py");
    let mut child = Command::new("python3")
        .arg(script)
        .arg("--reference")
        .arg(reference)
        .args(["--rendered", format])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let sent = serde_json::to_writer(child.stdin.take().unwrap(), documents);
    let status = child.wait().unwrap();
    assert!(status.success(), "{format} schema validator: {status}");
    sent.unwrap();
}
