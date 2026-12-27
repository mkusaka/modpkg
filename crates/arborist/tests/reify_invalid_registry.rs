//! Invalid tarball inputs accompanying the host replacement scenarios in
//! npm/cli workspaces/arborist/test/arborist/reify.js:3642,3682,3722 (ISC).
//! remote_tarball.rs exercises actual downloads against loopback servers.
//! npm may discard an unrecognized node and warn. Mod rejects an invalid
//! required registry dependency before publishing an incomplete tree.
use modpkg_arborist::{registry_resolved::registry_resolved, Arborist, Error};
use modpkg_pacote::registry::from_packument;
use serde_json::{json, Value};

const REGISTRY: &str = "https://registry.github.com";
const GIT: &str = "git+ssh://git@github.com:a/b/c.git#lkjadflkjasdf";
const BAD: &str = "hey been trying to break this test";

fn packument(name: &str, url: &str) -> Value {
    json!({
        "_id":name, "_rev":"lkjadflkjasdf", "name":name,
        "dist-tags":{"latest":"1.1.1"},
        "versions":{"1.1.1":{"name":name,"version":"1.1.1","dist":{"tarball":url}}}
    })
}

#[test]
fn replacement_never_authorizes_non_http_registry_archives() {
    for (mode, host, expected) in [
        ("never", "registry.npmjs.org", "registry.npmjs.org"),
        ("npmjs", "registry.npmjs.org", "registry.github.com"),
        ("always", "registry.garbage.org", "registry.github.com"),
    ] {
        let archive = format!("https://{host}/abbrev/-/abbrev-1.1.1.tgz");
        let target = format!("https://{expected}/abbrev/-/abbrev-1.1.1.tgz");
        assert_eq!(registry_resolved(&archive, REGISTRY, mode), Some(target));
        assert_eq!(registry_resolved(GIT, REGISTRY, mode).as_deref(), Some(GIT));
        assert_eq!(registry_resolved(BAD, REGISTRY, mode), None);
        for (name, url) in [("gitssh", GIT), ("notaurl", BAD)] {
            let input = packument(name, url);
            let error = from_packument(&input, name, "1.1.1", &Default::default()).unwrap_err();
            assert!(error.contains("dist.tarball"), "{error}");
        }
        let unsigned = packument("abbrev", &archive);
        let err = from_packument(&unsigned, "abbrev", "1.1.1", &Default::default()).unwrap_err();
        assert!(err.contains("EINTEGRITY"), "{err}");
    }
}

#[test]
fn mixed_registry_metadata_fails_before_any_extraction() {
    let root = json!({
        "name":"myproject","version":"1.0.0",
        "dependencies":{"abbrev":"1.1.1","gitssh":"1.1.1","notaurl":"1.1.1"}
    });
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let result = arb.build_ideal_tree_at(root, None, &[], |edge| {
        let url = match edge.name.as_str() {
            "abbrev" => "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz",
            "gitssh" => GIT,
            "notaurl" => BAD,
            _ => panic!("unexpected request"),
        };
        let mut input = packument(&edge.name, url);
        // A valid pin isolates rejection of the non-HTTP tarballs.
        input["versions"]["1.1.1"]["dist"]["shasum"] =
            "a9993e364706816aba3e25717850c26c9cd0d89d".into();
        from_packument(&input, &edge.name, &edge.spec, &Default::default())
            .map_err(|e| Error::new("EFETCH", e))
    });
    let error = result.unwrap_err();
    assert!(error.to_string().contains("dist.tarball"), "{error}");
    assert!(!dir.path().join("node_modules").exists());
}
