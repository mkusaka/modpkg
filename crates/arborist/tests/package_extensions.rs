//! npm/cli workspaces/arborist/test/package-extensions.js.
use modpkg_arborist::package_extensions::{
    canonical_hash, canonical_stringify, parse_selector, range_matches, PackageExtensions,
};
use serde_json::{json, Value};
fn rules(obj: Value) -> PackageExtensions {
    PackageExtensions::new(Some(&obj)).unwrap()
}
#[test]
fn selectors() {
    for (key, name, range) in [
        ("foo", "foo", None),
        ("foo@1", "foo", Some("1")),
        ("@scope/foo", "@scope/foo", None),
        ("@scope/foo@^2.3.0", "@scope/foo", Some("^2.3.0")),
    ] {
        assert_eq!(parse_selector(key).unwrap(), (name, range));
    }
    // JSON object keys and the Rust selector API are both string-only.
    for key in [
        "",
        "foo@latest",
        "foo@next",
        "foo@git+https://x.com/a.git",
        "foo@file:../x",
        "foo@npm:bar@1",
        "foo@https://x.com/a.tgz",
        "foo@",
        "foo@ ",
        "@scope/foo@",
        "  @1",
        " space ",
        ".hidden",
    ] {
        assert_eq!(
            parse_selector(key).unwrap_err().code,
            "EEXTENSIONSELECTOR",
            "{key}"
        );
    }
}
#[test]
fn ranges() {
    for version in ["1.2.3", "not-semver"] {
        assert!(range_matches(None, version));
    }
    assert!(range_matches(Some("1"), "1.2.3"));
    for version in ["2.0.0", "not-semver"] {
        assert!(!range_matches(Some("1"), version));
    }
}
#[test]
fn constructor() {
    assert!(PackageExtensions::new(None).unwrap().hash.is_none());
    assert!(rules(json!({})).hash.is_some());
    let check =
        |v: Value, code| assert_eq!(PackageExtensions::new(Some(&v)).unwrap_err().code, code);
    for v in [Value::Null, json!([]), json!("x"), json!(5)] {
        check(v, "EEXTENSIONROOT");
    }
    check(
        json!({"foo":{"devDependencies":{"a":"1"}}}),
        "EEXTENSIONFIELD",
    );
    for v in [json!({"foo":{"dependencies":[]}}), json!({"foo":"bar"})] {
        check(v, "EEXTENSIONVALUE");
    }
    for v in [Value::Null, json!(false), json!("-")] {
        check(
            json!({"foo":{"dependencies":{"bar":v}}}),
            "EEXTENSIONDELETE",
        );
    }
    for v in [Value::Null, json!(false), json!("-"), json!("x"), json!(5)] {
        check(
            json!({"foo":{"peerDependenciesMeta":{"bar":v}}}),
            "EEXTENSIONVALUE",
        );
    }
}
#[test]
fn matching() {
    let ext = rules(json!({"foo":{"dependencies":{"a":"1"}},"bar@^2":{"dependencies":{"b":"1"}}}));
    for (name, version, key) in [
        ("foo", "9.9.9", Some("foo")),
        ("bar", "2.5.0", Some("bar@^2")),
        ("bar", "1.0.0", None),
        ("nope", "1.0.0", None),
    ] {
        assert_eq!(
            ext.selector(name, version).unwrap().map(|x| x.key.as_str()),
            key
        );
    }
    let ext = rules(json!({"foo":{},"foo@1":{}}));
    assert!(ext.would_match("foo", "1.2.3"));
    assert_eq!(
        ext.selector("foo", "1.2.3").unwrap_err().code,
        "EEXTENSIONCONFLICT"
    );
    assert_eq!(ext.selector("foo", "2.0.0").unwrap().unwrap().key, "foo");
}
#[test]
fn add_deps() {
    let ext = rules(
        json!({"foo":{"dependencies":{"missing-dep":"^2.0.0"},"optionalDependencies":{"opt-dep":"^1.0.0"}}}),
    );
    let r = ext
        .apply(&json!({"name":"foo","version":"1.0.0","dependencies":{"existing":"^1"}}))
        .unwrap()
        .unwrap();
    assert_eq!(
        r.pkg["dependencies"],
        json!({"existing":"^1","missing-dep":"^2.0.0"})
    );
    assert_eq!(r.pkg["optionalDependencies"], json!({"opt-dep":"^1.0.0"}));
    assert_eq!(
        r.applied,
        json!({"selector":"foo","dependencies":["missing-dep"],"optionalDependencies":["opt-dep"]})
    );
}
#[test]
fn isolated_input() {
    let ext = rules(json!({"foo":{"dependencies":{"bar":"^1"}}}));
    let input = json!({"name":"foo","version":"1.0.0","dependencies":{"a":"1"}});
    let mut result = ext.apply(&input).unwrap().unwrap();
    result.pkg["dependencies"]["a"] = json!("other");
    assert_eq!(input["dependencies"], json!({"a":"1"}));
}
// npm/cli 7acc3775 test/package-extensions.js "apply: rejects replacing
// an existing normal dependency". Identify both sides of the conflict.
#[test]
fn duplicates() {
    for old in ["dependencies", "optionalDependencies"] {
        for new in ["dependencies", "optionalDependencies"] {
            let ext = rules(json!({"foo":{(new):{"bar":"^2"}}}));
            let input = json!({"name":"foo","version":"1.0.0",(old):{"bar":"^1"}});
            let error = ext.apply(&input).unwrap_err();
            assert_eq!(error.code, "EEXTENSIONDUPDEP");
            let detail = format!(".{new}.bar conflicts with the package's existing {old}.bar");
            assert!(error.message.contains(&detail), "{}", error.message);
        }
    }
}
#[test]
fn peer_ranges() {
    let ext = rules(json!({"foo":{"peerDependencies":{"typescript":">=5","react":"^18"}}}));
    let r=ext.apply(&json!({"name":"foo","version":"1.0.0","peerDependencies":{"typescript":">=4","vue":"^3"}})).unwrap().unwrap();
    assert_eq!(
        r.pkg["peerDependencies"],
        json!({"typescript":">=5","vue":"^3","react":"^18"})
    );
    assert_eq!(
        r.applied["peerDependencies"],
        json!(["typescript", "react"])
    );
}
#[test]
fn peer_meta() {
    let ext = rules(json!({"foo":{"peerDependenciesMeta":{"typescript":{"optional":true}}}}));
    let r=ext.apply(&json!({"name":"foo","version":"1.0.0","peerDependencies":{"typescript":">=5"},"peerDependenciesMeta":{"typescript":{"somethingElse":true}}})).unwrap().unwrap();
    assert_eq!(
        r.pkg["peerDependenciesMeta"]["typescript"],
        json!({"somethingElse":true,"optional":true})
    );
}
#[test]
fn new_optional_peer() {
    let ext = rules(
        json!({"foo":{"peerDependencies":{"typescript":">=5"},"peerDependenciesMeta":{"typescript":{"optional":true}}}}),
    );
    let r = ext
        .apply(&json!({"name":"foo","version":"1.0.0"}))
        .unwrap()
        .unwrap();
    assert_eq!(r.pkg["peerDependencies"], json!({"typescript":">=5"}));
    assert_eq!(
        r.pkg["peerDependenciesMeta"],
        json!({"typescript":{"optional":true}})
    );
}
#[test]
fn orphan() {
    let ext = rules(json!({"foo":{"peerDependenciesMeta":{"typescript":{"optional":true}}}}));
    assert_eq!(
        ext.apply(&json!({"name":"foo","version":"1.0.0"}))
            .unwrap_err()
            .code,
        "EEXTENSIONORPHANMETA"
    );
}
#[test]
fn peer_overlap() {
    let ext = rules(json!({"foo":{"peerDependencies":{"bar":"^1"}}}));
    let r = ext
        .apply(&json!({"name":"foo","version":"1.0.0","dependencies":{"bar":"^1"}}))
        .unwrap()
        .unwrap();
    for field in ["dependencies", "peerDependencies"] {
        assert_eq!(r.pkg[field], json!({"bar":"^1"}));
    }
}
#[test]
fn no_match() {
    let ext = rules(json!({"foo":{"dependencies":{"a":"1"}}}));
    assert!(ext.apply(&Value::Null).unwrap().is_none());
    assert!(ext
        .apply(&json!({"name":"other","version":"1.0.0"}))
        .unwrap()
        .is_none());
    assert!(PackageExtensions::default()
        .apply(&json!({"name":"foo","version":"1"}))
        .unwrap()
        .is_none());
}
#[test]
fn hash_order() {
    let hash = |v| canonical_hash(&v).unwrap();
    let a =
        hash(json!({"foo":{"dependencies":{"a":"1","b":"2"}},"bar":{"dependencies":{"c":"3"}}}));
    let b =
        hash(json!({"bar":{"dependencies":{"c":"3"}},"foo":{"dependencies":{"b":"2","a":"1"}}}));
    assert_eq!(a, b);
    assert_ne!(a, hash(json!({"foo":{"dependencies":{"a":"1.0.0"}}})));
    assert!(a.starts_with("sha512-"));
    assert_eq!(
        canonical_stringify(&json!({"b":1,"a":2})),
        r#"{"a":2,"b":1}"#
    );
    assert_eq!(canonical_stringify(&json!({"a":[3,1]})), r#"{"a":[3,1]}"#);
}
#[test]
fn instance_hash() {
    let v = json!({"foo":{"dependencies":{"bar":"^1"}}});
    assert_eq!(rules(v.clone()).hash, Some(canonical_hash(&v).unwrap()));
}

// npm/cli 7acc3775 test/package-extensions.js "parseSelector" and the
// corresponding diagnostics in lib/package-extensions.js.
#[test]
fn selector_errors_distinguish_name_blank_range_and_non_semver() {
    for (key, reason) in [
        (".hidden", "Invalid package name"),
        ("@scope/foo@", "Use the name only"),
        ("foo@\u{feff}", "Use the name only"),
        ("foo@latest", "Invalid version range"),
    ] {
        let error = parse_selector(key).unwrap_err();
        assert_eq!(error.code, "EEXTENSIONSELECTOR");
        assert!(error.message.contains(reason), "{}", error.message);
        assert!(error.message.contains(key));
    }
}

// npm/cli 7acc3775 test/package-extensions.js "constructor validation",
// combining failures to check validateExtensionObject's error priority.
#[test]
fn extension_field_errors_precede_entry_errors() {
    for (fields, code, detail) in [
        (
            json!({"dependencies":{"a":false},"scripts":{}}),
            "EEXTENSIONFIELD",
            "scripts",
        ),
        (
            json!({"dependencies":{"a":false},"peerDependencies":[]}),
            "EEXTENSIONVALUE",
            ".peerDependencies must be an object",
        ),
        (
            json!({"peerDependenciesMeta":{"x":false},"dependencies":{"a":null}}),
            "EEXTENSIONDELETE",
            ".dependencies.a attempts deletion",
        ),
    ] {
        let error = PackageExtensions::new(Some(&json!({"foo":fields}))).unwrap_err();
        assert_eq!(error.code, code);
        assert!(error.message.contains(detail), "{}", error.message);
    }
}

// npm/cli 7acc3775 test/package-extensions.js "match": include every
// overlapping selector in declaration order, skipping nonmatching ranges.
#[test]
fn conflict_lists_all_matching_selectors() {
    let ext = rules(json!({"foo@^1":{},"foo@2":{},"foo":{},"foo@1.2":{}}));
    let error = ext.selector("foo", "1.2.3").unwrap_err();
    assert_eq!(error.code, "EEXTENSIONCONFLICT");
    assert_eq!(
        error.message,
        "Multiple packageExtensions selectors match foo@1.2.3: \
         \"foo@^1\", \"foo\", \"foo@1.2\". Narrow or remove one of the overlapping rules."
    );
}

// npm/cli 7acc3775 test/package-extensions.js "apply: add missing
// dependencies and optionalDependencies" and applyExtension's || {} fallback.
#[test]
fn extension_initializes_falsy_maps_only_when_needed() {
    let ext = rules(json!({"foo":{
        "dependencies":{"bar":"1"},
        "optionalDependencies":{},
        "peerDependencies":{"host":"2"},
        "peerDependenciesMeta":{"host":{"optional":true}}
    }}));
    for value in [json!(false), json!(0), json!(""), Value::Null] {
        let input = json!({
            "name":"foo","version":"1.0.0",
            "dependencies":value,"optionalDependencies":value,
            "peerDependencies":value,"peerDependenciesMeta":value
        });
        let result = ext.apply(&input).unwrap().unwrap();
        assert_eq!(result.pkg["dependencies"]["bar"], "1");
        assert_eq!(result.pkg["optionalDependencies"], value);
        assert_eq!(result.pkg["peerDependencies"]["host"], "2");
        assert_eq!(result.pkg["peerDependenciesMeta"]["host"]["optional"], true);
        assert_eq!(input["dependencies"], value);
    }
}

// npm/cli 7acc3775 test/package-extensions.js "canonical hash is
// order-independent and value-sensitive". Node JSON.stringify thresholds
// and integer rounding also apply inside arbitrary peer metadata.
#[test]
fn canonical_numbers_match_javascript_in_lock_hashes() {
    let numbers = json!([1e-7, 1e-6, 1e-5, 1e20, 1e21, -0.0, 9007199254740993u64]);
    assert_eq!(
        canonical_stringify(&numbers),
        "[1e-7,0.000001,0.00001,100000000000000000000,1e+21,0,9007199254740992]"
    );
    let ext = rules(json!({"foo":{"peerDependenciesMeta":{
        "bar":{"ratings":[1e-6,1e21,9007199254740993u64]}
    }}}));
    let expected = "sha512-1GhOQZpYrwpqLOy/10LjVLVZyj1g4qiEPvqBKO5sCiTeg3hS\
                    7EXwDaVsZ9fVbOvucAkV79B8utmuaFSd1yR8Mg==";
    assert_eq!(ext.hash.as_deref(), Some(expected));
}

#[test]
fn canonical_metadata_preserves_array_order_and_sorts_utf16_keys() {
    let input = json!({"\u{e000}":null,"😀":[true,false,{"z":"\n","a":"\""}]});
    assert_eq!(
        canonical_stringify(&input),
        "{\"😀\":[true,false,{\"a\":\"\\\"\",\"z\":\"\\n\"}],\"\u{e000}\":null}"
    );
}

// npm/cli 7acc3775 test/package-extensions.js "apply: orphan
// peerDependenciesMeta is an error" and applyExtension provenance.
// Object.entries order controls both the arrays and the first diagnostic.
#[test]
fn numeric_extension_keys_in_provenance_and_diagnostics() {
    let pkg = json!({"name":"pkg","version":"1.0.0"});
    let ext = rules(json!({"pkg":{"dependencies":{"z":"1","01":"1","4":"1","2":"1"}}}));
    let result = ext.apply(&pkg).unwrap().unwrap();
    assert_eq!(result.applied["dependencies"], json!(["2", "4", "z", "01"]));

    let ext = rules(json!({"pkg":{"peerDependenciesMeta":{"z":{},"4":{}}}}));
    let error = ext.apply(&pkg).unwrap_err();
    assert_eq!(error.code, "EEXTENSIONORPHANMETA");
    assert_eq!(
        error.message,
        "packageExtensions[\"pkg\"].peerDependenciesMeta.4 has no corresponding \
         peerDependencies.4 after extension application."
    );
    let raw = json!({"pkg":{"dependencies":{"z":false,"2":false}}});
    let error = PackageExtensions::new(Some(&raw)).unwrap_err();
    assert_eq!(error.code, "EEXTENSIONDELETE");
    assert!(error.message.contains(".dependencies.2 attempts deletion"));

    let selectors = rules(json!({"1@^1":{},"1":{}}));
    let error = selectors.selector("1", "1.0.0").unwrap_err();
    assert!(error.message.contains("\"1\", \"1@^1\""));
}
