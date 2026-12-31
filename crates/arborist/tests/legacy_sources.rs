//! npm/cli workspaces/arborist/test/{shrinkwrap,version-from-tgz}.js.
use modpkg_arborist::{Arborist, Flags, Shrinkwrap};
use serde_json::json;

const URL: &str = "https://private.registry.org/deadbeef/registry/-/registry-1.2.3.tgz";

#[test]
fn registry_and_remote_share_a_tarball() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
    "":{"name":"root","dependencies":{"registry":"^1.0.0","tar":URL}},
    "node_modules/registry":{"version":"1.2.3","resolved":URL,"integrity":"sha512-registry"},
    "node_modules/tar":{"version":"1.2.3","resolved":URL,"integrity":"sha512-registry"}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let registry = tree.inventory.get("node_modules/registry").unwrap();
    assert_eq!(
        Shrinkwrap::meta_from_node(registry, Flags::default()).unwrap()["resolved"],
        URL
    );
    for omit in [false, true] {
        let lock = tree.lockfile_for_install(Some(2), omit).unwrap();
        let expected = if omit { None } else { Some(URL) };
        assert_eq!(
            lock["packages"]["node_modules/registry"]["resolved"].as_str(),
            expected
        );
        assert_eq!(
            lock["dependencies"]["registry"]["resolved"].as_str(),
            expected
        );
        assert_eq!(lock["packages"]["node_modules/tar"]["resolved"], URL);
        let tar = &lock["dependencies"]["tar"];
        assert_eq!(tar["version"], URL);
        assert_eq!(tar["integrity"], "sha512-registry");
        assert!(tar.get("resolved").is_none());
        let v1 = tree.lockfile_for_install(Some(1), omit).unwrap();
        assert_eq!(v1["dependencies"], lock["dependencies"]);
    }
}

#[test]
fn migrate_registry_and_remote_versions() {
    for (name, source, actual) in [
        (
            "asdf-foo",
            "https://x.y/p/a/t/h/asdf-foo-1.2.3.tgz",
            "asdf-foo",
        ),
        (
            "@asdf/foo",
            "https://x.y/p/a/t/h/@asdf%2ffoo/-/foo-1.2.3.tgz",
            "@asdf/foo",
        ),
        (
            "blorg",
            "https://x.y/p/a/t/h/@asdf%2ffoo/-/foo-1.2.3.tgz",
            "@asdf/foo",
        ),
        (
            "blorg",
            "https://x.y/p/a/t/h/@asdf%2Ffoo/-/foo-1.2.3.tgz",
            "@asdf/foo",
        ),
        (
            "blorg",
            "https://x.y/p/a/t/h/@asdf/foo/-/foo-1.2.3.tgz",
            "@asdf/foo",
        ),
        (
            "x",
            "https://x.y/p/a/t/h/-/@foo/$bar/-/@asdf/foo/-/foo-1.2.3.tgz",
            "@asdf/foo",
        ),
    ] {
        let lock=Shrinkwrap::from_json(json!({"lockfileVersion":1,"dependencies":{(name):{"version":source,"integrity":"sha512-registry"}}})).unwrap();
        let entry = &lock.packages[&format!("node_modules/{name}")];
        assert_eq!(entry["version"], "1.2.3");
        assert_eq!(entry["resolved"], source);
        assert_eq!(entry["integrity"], "sha512-registry");
        assert_eq!(entry["name"].as_str().unwrap_or(name), actual);
    }
}

#[test]
fn do_not_guess_version_from_unknown_tarball() {
    for source in [
        "https://x.y/p/a/t/h/-/@foo/$bar/-/@asdf/foo/foo-1.2.3.tgz",
        "https://x.y/-/-/foo-1.2.3.tgz",
        "https://host.com/api/v1/tar.gz/master",
        "https://example.org/x.tgz",
        "https://example.org/x-a3wasf.tgz",
    ] {
        let lock = Shrinkwrap::from_json(
            json!({"lockfileVersion":1,"dependencies":{"x":{"version":source}}}),
        )
        .unwrap();
        let entry = &lock.packages["node_modules/x"];
        assert_eq!(entry["resolved"], source);
        assert!(entry.get("version").is_none());
    }
}

#[test]
fn invalid_remote_request_cannot_replace_a_valid_registry_request() {
    let stale = "https://example.org/stale.tgz";
    for valid_parent in [false, true] {
        let mut packages = json!({
            "":{"dependencies":{"registry":stale}},
            "node_modules/registry":{"version":"1.2.3","resolved":URL}
        });
        if valid_parent {
            packages[""]["dependencies"]["parent"] = json!("1");
            packages["node_modules/parent"] = json!({
                "version":"1.0.0","dependencies":{"registry":"^1"}
            });
        }
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":packages
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for version in [1, 2] {
            let data = tree.lockfile_with_version(Some(version)).unwrap();
            let entry = &data["dependencies"]["registry"];
            if valid_parent {
                assert_eq!(entry["version"], "1.2.3");
                assert_eq!(entry["resolved"], URL);
            } else {
                assert_eq!(entry["version"], URL);
                assert!(entry.get("resolved").is_none());
            }
        }
    }
}

// npm/cli 7acc3775 Shrinkwrap.metaFromNode and override-resolves.js.
// npm 11.21.3 loadVirtual + commit bases omission on the incoming specs
// even when a registry range has a nonstandard pin in the loaded lock.
#[test]
fn registry_omission_uses_requests_instead_of_the_recorded_url_scheme() {
    for source in [
        "HTTPS://example.test/a.tgz",
        "Http://example.test/a.tgz",
        "file:a.tgz",
        "git+https://example.test/a.git#abc",
    ] {
        let slot = "node_modules/a";
        let data = json!({
            "lockfileVersion":3,"packages":{
                "":{"name":"root","dependencies":{"a":"1","remote":URL}},
                (slot):{"version":"1.0.0","resolved":source},
                "node_modules/remote":{"version":"1.0.0","resolved":URL}
            }
        });
        let lock = Shrinkwrap::from_json(data).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let mut output = tree.lockfile_v3().unwrap();
        assert_eq!(output["packages"][slot]["resolved"], source);
        tree.omit_registry_urls(&mut output);
        assert!(output["packages"][slot].get("resolved").is_none());
        assert_eq!(output["packages"]["node_modules/remote"]["resolved"], URL);
        assert_eq!(tree.inventory.get(slot).unwrap().package["resolved"], source);
    }
}
