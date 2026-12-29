use modpkg_arborist::Arborist;
use modpkg_pacote::extracted::{extract_verified, ExtractionCache, VerifiedContent};
use modpkg_ssri::{from_data, Integrity};
use serde_json::json;
use std::fs;

#[test]
fn parallel_reify_groups_equivalent_pins_after_verifying_each_archive() {
    let bytes = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
    let primary = from_data(bytes, "sha512").unwrap();
    let weak = from_data(bytes, "sha256").unwrap();
    let unique = from_data(bytes, "sha384").unwrap();
    let mut lock = json!({"lockfileVersion": 3, "packages": {"": {"dependencies": {}}}});
    let pins = [
        ("primary", primary.to_string()),
        ("metadata", format!("{primary}?alias")),
        ("alternate", format!("{weak} {primary}")),
        ("pair", weak.to_string()),
        ("pair-metadata", format!("{weak}?alias")),
        ("unique", unique.to_string()),
    ];
    for (name, pin) in &pins {
        lock["packages"][""]["dependencies"][*name] = json!("npm:abbrev@1.1.1");
        lock["packages"][format!("node_modules/{name}")] = json!({
            "name": "abbrev", "version": "1.1.1", "integrity": pin,
            "resolved": "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz"
        });
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("package.json"), lock["packages"][""].to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let cache = ExtractionCache::default();
    Arborist::new(root)
        .reify_parallel_with_reuse(
            None,
            Default::default(),
            2,
            |node, dest, reuse| {
                let raw = node.package["integrity"].as_str().unwrap();
                let expected = lock["packages"][&node.location]["integrity"]
                    .as_str()
                    .unwrap();
                assert_eq!(raw, expected);
                let shared = match node.location.as_str() {
                    "node_modules/unique" => false,
                    "node_modules/pair" | "node_modules/pair-metadata" => {
                        !cfg!(any(target_os = "linux", windows))
                    }
                    _ => true,
                };
                assert_eq!(reuse, shared, "{}", node.location);
                let pin = Integrity::parse(raw).unwrap();
                let content = VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
                extract_verified(content, raw, dest, reuse.then_some(&cache)).unwrap();
                Ok(())
            },
            |_| panic!("frozen fixture unexpectedly fetched a manifest"),
        )
        .unwrap();
    let modules = root.join("node_modules");
    let original = fs::read(modules.join("primary/abbrev.js")).unwrap();
    fs::write(modules.join("primary/abbrev.js"), b"changed").unwrap();
    for name in ["metadata", "alternate", "pair", "pair-metadata", "unique"] {
        assert_eq!(
            fs::read(modules.join(name).join("abbrev.js")).unwrap(),
            original
        );
    }
    fs::write(modules.join("pair/abbrev.js"), b"changed pair").unwrap();
    assert_eq!(
        fs::read(modules.join("pair-metadata/abbrev.js")).unwrap(),
        original
    );
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        lock.to_string()
    );
}
