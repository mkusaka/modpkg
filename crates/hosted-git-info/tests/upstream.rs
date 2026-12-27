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

#[test]
fn to_string_respects_defaults() {
    // test/{github,gitlab,gist,bitbucket,sourcehut}.js
    for (path, shortcut) in [
        ("github.com/foo/bar", "github:foo/bar"),
        ("gitlab.com/foo/bar", "gitlab:foo/bar"),
        ("gist.github.com/foo/feedbeef", "gist:feedbeef"),
        ("bitbucket.org/foo/bar", "bitbucket:foo/bar"),
        ("git.sr.ht/~foo/bar", "sourcehut:~foo/bar"),
    ] {
        for (url, default) in [
            (format!("git+ssh://{path}"), "sshurl"),
            (format!("https://{path}"), "https"),
            (shortcut.to_owned(), "shortcut"),
        ] {
            let host = from_url(&url).unwrap();
            assert_eq!(host.representation, default, "{url}");
            assert_eq!(
                host.to_string(),
                host.render(default, false, false),
                "{url}"
            );
        }
    }
    let http = from_url("http://github.com/foo/bar").unwrap();
    assert_eq!(http.representation, "http");
    assert_eq!(http.to_string(), http.render("sshurl", false, false));
    let git = from_url("git://github.com/foo/bar").unwrap();
    assert_eq!(git.representation, "git");
    assert_eq!(git.to_string(), git.render("git", false, false));
}
