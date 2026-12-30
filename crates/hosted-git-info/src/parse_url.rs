use url::Url;

/// GitHost.parseUrl also handles bare SSH paths. GitHost.fromUrl uses
/// protocol-aware parsing and must not select a host from this fallback.
pub fn parse_url(input: &str) -> Option<Url> {
    if let Ok(url) = Url::parse(input) {
        return Some(url);
    }
    // correctUrl repairs the last colon before testing for a missing
    // protocol. A hostname starting with a digit cannot be a URL scheme.
    let mut corrected = std::borrow::Cow::Borrowed(input);
    repair_colon(&mut corrected);
    let base = corrected.split('#').next()?;
    if !base.contains(':') && !corrected.contains("//") {
        return Url::parse(&format!("git+ssh://{corrected}")).ok();
    }
    Url::parse(&corrected).ok()
}

pub(crate) fn parse_host_url(input: &str) -> Option<Url> {
    let base = input.split('#').next()?;
    let mut corrected = std::borrow::Cow::Borrowed(input);
    if !base.contains("://") && base.contains('@') && !base.starts_with("file:") {
        corrected = std::borrow::Cow::Owned(format!("git+ssh://{input}"));
    }
    if let Ok(url) = Url::parse(&corrected) {
        return Some(url);
    }
    repair_colon(&mut corrected);
    Url::parse(&corrected).ok()
}

// Correct scp-style syntax, leaving auth and ref delimiters intact.
fn repair_colon(corrected: &mut std::borrow::Cow<'_, str>) {
    let base = corrected.split('#').next().unwrap_or_default();
    if let Some(colon) = base.rfind(':')
        && base.rfind('@').is_none_or(|at| colon > at)
    {
        corrected.to_mut().replace_range(colon..=colon, "/");
    }
}

// npm/cli 7acc3775 hosted-git-info/lib/parse-url.js, correctUrl
// applies both repairs in sequence only after a failed URL parse.
#[test]
fn standalone_parser_adds_the_scheme_after_repairing_the_last_colon() {
    for reference in ["semver:^2", "tag@next"] {
        let input = format!("123.example:owner/pkg#{reference}");
        let url = parse_url(&input).unwrap();
        assert_eq!(url.scheme(), "git+ssh");
        assert_eq!(url.host_str(), Some("123.example"));
        assert_eq!(url.path(), "/owner/pkg");
        assert_eq!(url.fragment(), Some(reference));
        assert!(crate::from_url(&input).is_none());
    }
    assert!(parse_url("123.example:owner/pkg#ref//x").is_none());
    assert!(parse_url("123.example:org:repo").is_none());
    assert_eq!(parse_url("host:owner/pkg").unwrap().scheme(), "host");
}

// npm/hosted-git-info v10.1.1 test/parse-url.js "can parse git+ssh urls"
// and lib/parse-url.js correctUrl's no-colon fallback.
#[test]
fn bare_ssh_paths_are_only_repaired_by_the_standalone_parser() {
    for input in ["github.com/org/repo", "github.com/org/repo#semver:^1"] {
        let url = parse_url(input).unwrap();
        assert_eq!(url.scheme(), "git+ssh");
        assert_eq!(url.host_str(), Some("github.com"));
        assert_eq!(url.path(), "/org/repo");
        assert_eq!(url.fragment(), input.split_once('#').map(|(_, hash)| hash));
        assert!(crate::from_url(input).is_none());
    }
    let url = parse_url("git+ssh://git@abc:frontend/utils.git#6d45447e").unwrap();
    assert_eq!(url.host_str(), Some("abc"));
    assert_eq!(url.path(), "/frontend/utils.git");
    assert_eq!(url.fragment(), Some("6d45447e"));
}
