//! npm/node-semver test/index.js. The descriptor flags are specific to the
//! JavaScript export and are checked separately in tools/semver-diff.cjs.
use modpkg_node_semver::{SEMVER_SPEC_VERSION, preload};

#[test]
fn public_spec_version() {
    const SPEC: &str = SEMVER_SPEC_VERSION;
    const LEGACY: &str = preload::SEMVER_SPEC_VERSION;
    assert_eq!(SPEC, "2.0.0");
    assert_eq!(LEGACY, SPEC);
}

#[test]
fn preserve_options_object() {
    use modpkg_node_semver::{Options, ParsedOptions};
    use std::collections::BTreeMap;

    fn unchanged<T>(value: &T) {
        let ParsedOptions::Object(borrowed) = ParsedOptions::object(value) else {
            panic!("object was coerced to flags");
        };
        assert!(std::ptr::eq(value, borrowed));
    }

    unchanged(&std::io::Error::other("hello"));
    unchanged(&("asdf", "g"));
    for keys in [
        vec!["loose"],
        vec!["rtl"],
        vec!["includePrerelease"],
        vec!["loose", "rtl"],
        vec!["loose", "includePrerelease"],
        vec!["rtl", "includePrerelease"],
    ] {
        let obj = keys
            .into_iter()
            .map(|k| (k, true))
            .collect::<BTreeMap<_, _>>();
        unchanged(&obj);
    }
    unchanged(&(true, ("a", 1), ("rtl", false)));
    let input = BTreeMap::from([("loose", 1), ("rtl", 2), ("includePrerelease", 10)]);
    unchanged(&input);
    let opts = ParsedOptions::object(&input).resolve(|values| Options {
        loose: values["loose"] != 0,
        include_prerelease: values["includePrerelease"] != 0,
    });
    assert!(opts.loose && opts.include_prerelease);
    assert_eq!(input["rtl"], 2);
    let flags = ParsedOptions::<()>::flags(true).resolve(|_| unreachable!());
    assert_eq!(flags, Options::from(true));
}
