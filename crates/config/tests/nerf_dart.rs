//! Upstream test/nerf-dart.js
use modpkg_config::nerf_dart;
#[test]
fn registry_identifier() {
    for root in [
        "registry.npmjs.org/",
        "my-couch:5984/registry/_design/app/rewrite/",
    ] {
        for suffix in [
            "",
            "package-name",
            "package-name?write=true",
            "@scope%2fpackage-name",
            "@scope%2fpackage-name?write=true",
            "#hash",
            "?write=true#hash",
            "package-name?write=true#hash",
            "package-name#hash",
            "@scope%2fpackage-name?write=true#hash",
            "@scope%2fpackage-name#hash",
        ] {
            assert_eq!(
                nerf_dart(&format!("https://{root}{suffix}")).unwrap(),
                format!("//{root}")
            );
        }
        assert_eq!(
            nerf_dart(&format!(
                "https://username:password@{root}package-name?write=true"
            ))
            .unwrap(),
            format!("//{root}")
        );
    }
    assert_eq!(
        nerf_dart("https://registry.npmjs.org").unwrap(),
        "//registry.npmjs.org/"
    );
    assert!(nerf_dart("not a valid url").is_err());
}
