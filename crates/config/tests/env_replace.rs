//! Upstream test/env-replace.js
use modpkg_config::env_replace;
use std::collections::BTreeMap;
#[test]
fn escape_and_replace() {
    let env = BTreeMap::from([("foo".into(), "bar".into()), ("bar".into(), "baz".into())]);
    for (input, expected) in [
        (r"${foo}", "bar"),
        (r"${foo?}", "bar"),
        (r"${foo}${bar}", "barbaz"),
        (r"${foo?}${baz?}", "bar"),
        (r"\${foo}", r"${foo}"),
        (r"\\${foo}", r"\bar"),
        (r"\\\${foo}", r"\${foo}"),
        (r"${baz}", r"${baz}"),
        (r"\${baz}", r"${baz}"),
        (r"\\${baz}", r"\${baz}"),
        (r"\${foo?}", r"${foo?}"),
        (r"\\${foo?}", r"\bar"),
        (r"${baz?}", ""),
        (r"\${baz?}", r"${baz?}"),
        (r"\\${baz?}", "\\"),
    ] {
        assert_eq!(env_replace(input, &env), expected, "{input}");
    }
}
