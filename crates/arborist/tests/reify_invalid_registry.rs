//! Invalid tarball inputs accompanying the host replacement scenarios in
//! npm/cli workspaces/arborist/test/arborist/reify.js:3612,3642,3682,3722 (ISC).
//! remote_tarball.rs exercises actual downloads against loopback servers.
//! npm may discard an unrecognized node and warn. Mod rejects an invalid
//! required registry dependency before publishing an incomplete tree.
use modpkg_arborist::{registry_resolved::registry_resolved, Arborist, Error, Node};
use modpkg_pacote::registry::from_packument;
use modpkg_ssri::Integrity;
use serde_json::{json, Value};

const ARCHIVE: &[u8] = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
const PIN: &str = "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==";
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

// Reify's upstream mock accepts a Git spec without ever invoking Git. Keep
// the mixed packument fixture at the planning boundary. Only the independently
// pinned HTTP entry below can be installed. Never synthesize a required
// package for a malformed URL.
fn plan(arb: &Arborist, name: &str, url: &str) -> Option<String> {
    let doc = packument(name, url);
    let mut pkg = doc["versions"]["1.1.1"].clone();
    pkg["resolved"] = pkg["dist"]["tarball"].clone();
    let node = Node::new(&format!("node_modules/{name}"), pkg).unwrap();
    arb.extraction_spec(&node)
}

// Replay npm's mocked pacote.extract at the reify dispatch boundary. Git
// succeeds without a checkout. Only the archive with an independent pin
// (pacote/tests/fixtures/abbrev-manifest-file.json) can reach the filesystem.
fn replay_extractions(arb: &Arborist, dependencies: &[(&str, &str, Option<String>)]) {
    let mut root = json!({"name":"myproject","version":"1.0.0","dependencies":{}});
    for (name, _, _) in dependencies {
        root["dependencies"][*name] = "1.1.1".into();
    }
    let tree = arb
        .build_ideal_tree_at(root, None, &[], |edge| {
            let (_, url, _) = dependencies
                .iter()
                .find(|(name, _, _)| *name == edge.name.as_str())
                .unwrap();
            let doc = packument(&edge.name, url);
            let (version, mut pkg) = modpkg_npm_pick_manifest::pick_manifest_with_key(
                &doc,
                &edge.spec,
                &Default::default(),
            )
            .unwrap();
            assert_eq!(version, "1.1.1");
            assert_eq!(pkg["name"], edge.name);
            pkg["resolved"] = pkg["dist"]["tarball"].clone();
            Ok(pkg)
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), dependencies.len() + 1);
    let staging = tempfile::tempdir().unwrap();
    let mut warnings = Vec::new();
    let mut discarded = Vec::new();
    for (name, url, expected) in dependencies {
        let path = format!("node_modules/{name}");
        let node = tree.inventory.get(&path).unwrap();
        assert_eq!(node.package["resolved"], *url);
        assert_eq!(&arb.extraction_spec(node), expected);
        let outcome = node.dispatch_extraction(
            arb.registry(),
            arb.replace_registry_host(),
            |message| warnings.push(message.to_owned()),
            |package, source| {
                let spec = format!("{package}@{source}");
                assert_eq!(Some(spec.as_str()), expected.as_deref());
                match package {
                    "gitssh" => assert_eq!(source, *url),
                    "abbrev" => {
                        let dest = staging.path().join(package);
                        std::fs::create_dir(&dest).unwrap();
                        Integrity::parse(PIN).unwrap().check_data(ARCHIVE).unwrap();
                        modpkg_pacote::extract(ARCHIVE, &dest).unwrap();
                        let bytes = std::fs::read(dest.join("package.json")).unwrap();
                        let manifest: Value = serde_json::from_slice(&bytes).unwrap();
                        assert_eq!(manifest["name"], package);
                        assert_eq!(manifest["version"], "1.1.1");
                    }
                    _ => panic!("unexpected extraction: {spec}"),
                }
            },
        );
        assert_eq!(outcome.is_some(), expected.is_some());
        if outcome.is_none() {
            discarded.push(*name);
        }
    }
    assert!(!staging.path().join("gitssh").exists());
    assert!(!staging.path().join("notaurl").exists());
    if dependencies.len() == 1 {
        assert!(warnings.is_empty());
        assert!(discarded.is_empty());
    } else {
        assert_eq!(discarded, ["notaurl"]);
        assert_eq!(
            warnings,
            [concat!(
                "invalid or damaged lockfile detected\n",
                "please re-try this operation once it completes\n",
                "so that the damage can be corrected, or perform\n",
                "a fresh install with no lockfile if the problem persists."
            )]
        );
    }
    // Unlike npm's mocked extraction, publishing this invalid graph is still
    // forbidden. No transport callback can make a required node disappear.
    let error = arb
        .reify_tree(tree, Default::default(), |_, _| panic!("invalid install"))
        .unwrap_err();
    assert!(matches!(error.code, "ENOTSUP" | "EINVALIDGIT"));
    assert!(!arb.path.join("node_modules").exists());
}

// npm/cli reify.js:3612. The mock extractor accepts this custom Git host.
#[test]
fn custom_git_host_is_preserved_in_the_extraction_plan() {
    let dir = tempfile::tempdir().unwrap();
    let options = json!({"registry": REGISTRY});
    let arb = Arborist::from_options(dir.path(), &options).unwrap();
    let url = "git+ssh://git@customgit.com:a/b/c.git#lkjadflkjasdf";
    replay_extractions(&arb, &[("gitssh", url, Some(format!("gitssh@{url}")))]);
}

fn host_replacement(mode: &str, source: &str, expected: &str) {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let options = json!({"registry": REGISTRY, "replaceRegistryHost": mode});
    let arb = Arborist::from_options(root, &options).unwrap();
    let url = format!("https://{source}/abbrev/-/abbrev-1.1.1.tgz");
    let target = format!("abbrev@https://{expected}/abbrev/-/abbrev-1.1.1.tgz");
    replay_extractions(
        &arb,
        &[
            ("abbrev", &url, Some(target.clone())),
            ("gitssh", GIT, Some(format!("gitssh@{GIT}"))),
            ("notaurl", BAD, None),
        ],
    );
    assert_eq!(plan(&arb, "abbrev", &url), Some(target.clone()));
    assert_eq!(plan(&arb, "gitssh", GIT), Some(format!("gitssh@{GIT}")));
    assert_eq!(plan(&arb, "notaurl", BAD), None);

    let pkg = json!({"name":"myproject","version":"1.0.0","dependencies":{"abbrev":"1.1.1"}});
    let lock = json!({"name":"myproject","version":"1.0.0","lockfileVersion":3,"packages":{
        "":pkg,"node_modules/abbrev":{"version":"1.1.1","resolved":url,"integrity":PIN}
    }});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let mut requests = 0;
    let tree = arb
        .reify(|node, dest| {
            requests += 1;
            let spec = arb.extraction_spec(node).unwrap();
            assert_eq!(spec, target);
            let sri = node.package["integrity"].as_str().unwrap();
            Integrity::parse(sri).unwrap().check_data(ARCHIVE).unwrap();
            modpkg_pacote::extract(ARCHIVE, dest).unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(requests, 1);
    let node = tree.inventory.get("node_modules/abbrev").unwrap();
    assert_eq!(node.package["resolved"], url);
    assert!(root.join("node_modules/abbrev/package.json").is_file());
}

#[test]
fn never_keeps_registry_source() {
    host_replacement("never", "registry.npmjs.org", "registry.npmjs.org");
}

#[test]
fn npmjs_rewrites_public_registry_source() {
    host_replacement("npmjs", "registry.npmjs.org", "registry.github.com");
}

#[test]
fn always_rewrites_other_registry_source() {
    host_replacement("always", "registry.garbage.org", "registry.github.com");
}

#[test]
fn only_missing_resolution_uses_the_package_version() {
    let arb = Arborist::new(".");
    let pkg = json!({"name":"abbrev","version":"1.1.1"});
    let node = Node::new("node_modules/alias", pkg).unwrap();
    assert_eq!(arb.extraction_spec(&node).as_deref(), Some("abbrev@1.1.1"));
    assert_eq!(plan(&arb, "abbrev", BAD), None);
}
