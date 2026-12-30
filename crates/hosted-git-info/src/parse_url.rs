use url::Url;

/// GitHost.parseUrl also handles bare SSH paths. GitHost.fromUrl uses
/// protocol-aware parsing and must not select a host from this fallback.
pub fn parse_url(input: &str) -> Option<Url> {
    if let Ok(url) = Url::parse(input) {
        return Some(url);
    }
    let base = input.split('#').next()?;
    if !base.contains(':') && !input.contains("//") {
        return Url::parse(&format!("git+ssh://{input}")).ok();
    }
    parse_host_url(input)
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
    // Correct scp-style syntax, leaving auth and ref delimiters intact.
    let base = corrected.split('#').next()?;
    let colon = base.rfind(':')?;
    if base.rfind('@').is_none_or(|at| colon > at) {
        corrected.to_mut().replace_range(colon..=colon, "/");
    }
    Url::parse(&corrected).ok()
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
