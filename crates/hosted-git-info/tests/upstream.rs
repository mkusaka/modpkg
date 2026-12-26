//! Native assertions for the valid and invalid URL tables in test/{github,gitlab,gist,bitbucket,sourcehut}.js.
use modpkg_hosted_git_info::{from_url, parse_url};

#[test]
fn valid_and_invalid_urls() {
    // Fields not asserted in the upstream case are '*'. '-' is an explicit null.
    for line in include_str!("hosts.tsv").lines() {
        let mut fields = line.split('\t');
        let arg = fields.next().unwrap();
        let Some(provider) = fields.next() else {
            assert!(from_url(arg).is_none(), "unexpected host for {arg}");
            continue;
        };
        let git = from_url(arg).unwrap_or_else(|| panic!("failed to parse {arg}"));
        assert_eq!(git.provider, provider, "{arg}");
        for actual in [
            Some(git.representation),
            Some(git.project.as_str()),
            git.user.as_deref(),
            git.committish.as_deref(),
            git.auth.as_deref(),
        ] {
            let want = fields.next().unwrap();
            if want != "*" {
                assert_eq!(actual.unwrap_or("-"), want, "{arg}");
            }
        }
    }
}

#[test]
fn invalid_hosts() {
    for arg in [
        "https://google.com",
        "git+ssh://git@nothosted.com/abc/def",
        "git://nothosted.com",
        "git+file:///foo/bar",
        "git+ssh://git@git.unlucky.com:RND/electron-tools/some-tool#2.0.1",
        "::",
        "",
    ] {
        assert!(from_url(arg).is_none(), "{arg}");
    }
}

#[test]
fn parse_url_protocols() {
    assert!(
        parse_url("git+ssh://git@abc:frontend/utils.git#6d45447e0c5eb6cd2e3edf05a8c5a9bb81950c79")
            .is_some()
    );
    assert!(parse_url("file:../../../global-prefix/lib/node_modules/@myscope/bar").is_some());
    assert_eq!(
        parse_url("foobar://user:host@path").unwrap().scheme(),
        "foobar"
    );
}
