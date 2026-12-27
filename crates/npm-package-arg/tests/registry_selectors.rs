//! Selector projections of npm/npm-package-arg lib/npa.js at e63b9418.
use modpkg_npm_package_arg::{Kind, npa};
use std::path::Path;

#[test]
fn javascript_trimming_preserves_raw_selectors() {
    for (selector, kind) in [
        ("next", Kind::Tag),
        ("1.2.3", Kind::Version),
        ("^1.2.3", Kind::Range),
    ] {
        let raw = format!(" \u{feff}{selector}\u{feff} ");
        let input = format!("pkg@{raw}");
        let parsed = npa(&input, Path::new(".")).unwrap();
        assert_eq!(parsed.raw, input);
        assert_eq!(parsed.raw_spec, raw);
        assert_eq!(parsed.kind, kind);
        assert_eq!(parsed.fetch_spec.as_deref(), Some(selector));
        assert_eq!(parsed.to_string(), format!("pkg@{selector}"));
    }
    for input in ["pkg@\u{85}next\u{85}", "pkg@ne\u{feff}xt"] {
        let err = npa(input, Path::new(".")).unwrap_err();
        assert_eq!(err.code, "EINVALIDTAGNAME");
    }
}

#[test]
fn scoped_alias_keeps_its_original_request_and_trims_the_target_tag() {
    let input = "alias@npm:@scope/real@\u{feff}next\u{feff}";
    let parsed = npa(input, Path::new(".")).unwrap();
    assert_eq!(parsed.kind, Kind::Alias);
    assert_eq!(parsed.to_string(), input);
    assert_eq!(parsed.fetch_spec, None);
    let target = parsed.sub_spec.unwrap();
    assert_eq!(target.kind, Kind::Tag);
    assert_eq!(target.name.as_deref(), Some("@scope/real"));
    assert_eq!(target.raw_spec, "\u{feff}next\u{feff}");
    assert_eq!(target.fetch_spec.as_deref(), Some("next"));
    assert_eq!(target.to_string(), "@scope/real@next");
}

#[test]
fn workspace_protocol_is_not_a_registry_tag_or_alias_selector() {
    for input in ["pkg@workspace:*", "alias@npm:@scope/real@workspace:^"] {
        let err = npa(input, Path::new(".")).unwrap_err();
        assert_eq!(err.code, "EUNSUPPORTEDPROTOCOL");
    }
}
