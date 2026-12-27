// Inputs and outputs captured from the pinned Arborist test/script-allowed.js.
// JSON arrays represent upstream Sets and <cwd> denotes the checkout path.
use modpkg_arborist::script_allowed::{matches_file, PolicySource};
use serde_json::{json, Value};

#[test]
fn upstream_script_policy() {
    let cwd = std::env::current_dir().unwrap();
    let mut raw = include_str!("fixtures/policy-cases.json").to_owned();
    // Only native paths get converted. Portable file: specs keep their slashes.
    for suffix in [
        "project/local-pkg.tgz",
        "project",
        "node_modules/sharp",
        "local-pkg",
    ] {
        let path = cwd.join(suffix.replace('/', std::path::MAIN_SEPARATOR_STR));
        let json = serde_json::to_string(&path).unwrap();
        raw = raw.replace(&format!("<cwd>/{suffix}"), &json[1..json.len() - 1]);
    }
    assert!(!raw.contains("<cwd>"));
    let cases: Value = serde_json::from_str(&raw).unwrap();
    let mut failures = vec![];
    for row in cases.as_array().unwrap() {
        for op in row["ops"].as_array().unwrap() {
            let node = &op[1][0];
            let src = PolicySource::from_node(node);
            let arg = &op[1][1];
            let actual = match op[0].as_str().unwrap() {
                "allowed" => json!(src.decision(arg)),
                "getTrustedRegistryIdentity" => json!(src
                    .trusted_identity()
                    .map(|(name, version)| json!({"name":name,"version":version}))),
                "trustedDisplay" => src.trusted_display(node),
                "matchFileOrDir" => json!(matches_file(
                    node["resolved"].as_str().unwrap(),
                    arg["saveSpec"].as_str(),
                    arg["fetchSpec"].as_str()
                )),
                _ => panic!("unknown policy method"),
            };
            if actual != op[2] {
                failures.push(format!(
                    "{} {arg} got {actual}, expected {}",
                    row["line"], op[2]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn safe_policy_keys() {
    let local = json!({"resolved":null,"root":{"path":"/project"},"realpath":"/project/other","linksIn":[{"resolved":"file:../other"}],"isRegistryDependency":false});
    let ssh = json!({"resolved":"git+ssh://git@github.com/foo/bar.git#deadbeefcafebabe1234567890abcdef12345678"});
    let https = json!({"resolved":"git+https://username-token@github.com/foo/bar.git#deadbeefcafebabe1234567890abcdef12345678","isRegistryDependency":false});
    for node in [local, ssh, https] {
        let policy = PolicySource::from_node(&node);
        let key = policy.source_key().unwrap();
        assert!(!key.contains("username-token") && !key.contains("git@"));
        assert_eq!(policy.decision(&json!({(key):true})), Some(true));
    }
    let reg = json!({"resolved":"https://registry.npmjs.org/pkg/-/pkg-1.0.0.tgz"});
    assert_eq!(PolicySource::from_node(&reg).source_key(), None);
    for url in [
        "https://user:password@example.test/archive.tgz",
        "https://username-token@example.test/archive.tgz",
        "https://example.test/archive.tgz?token=secret",
        "https:////user:password@example.test/archive.tgz",
        "https:////username-token@example.test/archive.tgz",
        "https://example.test/archive.tgz#access_token=secret",
        "bad name@@@",
        "http://[",
    ] {
        let node = json!({"resolved":url,"isRegistryDependency":false});
        assert_eq!(PolicySource::from_node(&node).source_key(), None);
    }
}

#[cfg(windows)]
#[test]
fn native_absolute_keys() {
    let node = json!({"resolved":r"file:C:\project\local-pkg.tgz","root":{"path":r"C:\project"}});
    let policy = PolicySource::from_node(&node);
    for key in [
        r"file:C:\project\local-pkg.tgz",
        "file:C:/project/local-pkg.tgz",
    ] {
        assert_eq!(policy.decision(&json!({(key):true})), Some(true));
    }
    assert_eq!(
        policy.decision(&json!({"file:C:/project/other-pkg.tgz":true})),
        None
    );
    let unc =
        json!({"resolved":r"file:\\server\share\local-pkg.tgz","root":{"path":r"C:\project"}});
    assert_eq!(
        PolicySource::from_node(&unc)
            .decision(&json!({"file:////server/share/local-pkg.tgz":true})),
        Some(true)
    );
}

#[test]
fn isolated_bundle_and_external_store() {
    use modpkg_arborist::{Arborist, Shrinkwrap};
    let bundle = "node_modules/bundled-pkg";
    let store = "node_modules/.store/store-pkg@1.0.0/node_modules/store-pkg";
    let mut packages =
        json!({"":{"name":"root","dependencies":{"bundled-pkg":"*","store-pkg":"*"}}});
    for (name, location, bundled) in [("bundled-pkg", bundle, true), ("store-pkg", store, false)] {
        packages[location] = json!({"name":name,"version":"1.0.0","inBundle":bundled,
            "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")});
    }
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let bundled = tree.bundled_locations();
    assert!(bundled.contains(bundle));
    assert!(!bundled.contains(store));
    assert!(tree.inventory.get(store).unwrap().is_in_store());
    let blocked = PolicySource::from_node(&packages[bundle]);
    assert_eq!(blocked.decision(&json!({"bundled-pkg":true})), None);
    assert_eq!(blocked.decision(&json!({"bundled-pkg@1.0.0":true})), None);
    assert_eq!(
        PolicySource::from_node(&packages[store]).decision(&json!({"store-pkg@1.0.0":true})),
        Some(true)
    );
}
