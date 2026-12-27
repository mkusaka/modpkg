//! Ported assertions from hosted-git-info/test/{github,bitbucket,gist,sourcehut,gitlab}.js (ISC).
use modpkg_hosted_git_info::from_url;
#[test]
fn github() {
    let parsed = from_url("git+ssh://github.com/foo/bar").unwrap();
    let extra = from_url("https://user@github.com/foo/bar#fix/bug").unwrap();
    assert_eq!(parsed.representation, "sshurl");
    assert_eq!(parsed.hash(), "");
    assert_eq!(
        parsed.render("ssh", false, false),
        "git@github.com:foo/bar.git"
    );
    assert_eq!(
        parsed.render("sshurl", false, false),
        "git+ssh://git@github.com/foo/bar.git"
    );
    assert_eq!(parsed.edit(""), "https://github.com/foo/bar");
    assert_eq!(
        parsed.edit("/lib/index.js"),
        "https://github.com/foo/bar/edit/HEAD/lib/index.js"
    );
    let overridden = modpkg_hosted_git_info::GitHost {
        committish: Some("docs".into()),
        ..parsed.clone()
    };
    assert_eq!(
        overridden.edit("/lib/index.js"),
        "https://github.com/foo/bar/edit/docs/lib/index.js"
    );
    assert_eq!(parsed.browse(None, None), "https://github.com/foo/bar");
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), None),
        "https://github.com/foo/bar/tree/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), Some("L100")),
        "https://github.com/foo/bar/tree/HEAD/lib/index.js#l100"
    );
    assert_eq!(
        parsed.browse_file("/lib/index.js", None),
        "https://github.com/foo/bar/blob/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.browse_file("/lib/index.js", Some("L100")),
        "https://github.com/foo/bar/blob/HEAD/lib/index.js#l100"
    );
    assert_eq!(parsed.docs(), "https://github.com/foo/bar#readme");
    assert_eq!(
        parsed.render("https", false, false),
        "git+https://github.com/foo/bar.git"
    );
    assert_eq!(parsed.render("shortcut", false, false), "github:foo/bar");
    assert_eq!(parsed.repository_path(), "foo/bar");
    assert_eq!(
        parsed.tarball(),
        "https://codeload.github.com/foo/bar/tar.gz/HEAD"
    );
    assert_eq!(
        parsed.file(""),
        "https://raw.githubusercontent.com/foo/bar/HEAD/"
    );
    assert_eq!(
        parsed.file("/lib/index.js"),
        "https://raw.githubusercontent.com/foo/bar/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.git().as_deref(),
        Some("git://github.com/foo/bar.git")
    );
    assert_eq!(
        parsed.bugs().as_deref(),
        Some("https://github.com/foo/bar/issues")
    );
    let overridden = modpkg_hosted_git_info::GitHost {
        committish: Some("fix/bug".into()),
        ..parsed.clone()
    };
    assert_eq!(
        overridden.docs(),
        "https://github.com/foo/bar/tree/fix%2Fbug#readme"
    );
    assert_eq!(extra.hash(), "#fix/bug");
    assert_eq!(
        extra.render("https", false, false),
        "git+https://user@github.com/foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("shortcut", false, false),
        "github:foo/bar#fix/bug"
    );
    assert_eq!(
        extra.render("ssh", false, false),
        "git@github.com:foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("sshurl", false, false),
        "git+ssh://git@github.com/foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.browse(None, None),
        "https://github.com/foo/bar/tree/fix%2Fbug"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), None),
        "https://github.com/foo/bar/tree/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), Some("L200")),
        "https://github.com/foo/bar/tree/fix%2Fbug/lib/index.js#l200"
    );
    assert_eq!(
        extra.docs(),
        "https://github.com/foo/bar/tree/fix%2Fbug#readme"
    );
    assert_eq!(
        extra.file(""),
        "https://user@raw.githubusercontent.com/foo/bar/fix%2Fbug/"
    );
    assert_eq!(
        extra.file("/lib/index.js"),
        "https://user@raw.githubusercontent.com/foo/bar/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.tarball(),
        "https://codeload.github.com/foo/bar/tar.gz/fix%2Fbug"
    );
    assert_eq!(
        extra.render("sshurl", false, true),
        "git+ssh://git@github.com/foo/bar.git"
    );
    assert_eq!(
        extra.render("sshurl", true, false),
        "ssh://git@github.com/foo/bar.git#fix/bug"
    );
}
#[test]
fn bitbucket() {
    let parsed = from_url("git+ssh://bitbucket.org/foo/bar").unwrap();
    let extra = from_url("https://user@bitbucket.org/foo/bar#fix/bug").unwrap();
    assert_eq!(parsed.representation, "sshurl");
    assert_eq!(parsed.hash(), "");
    assert_eq!(
        parsed.render("ssh", false, false),
        "git@bitbucket.org:foo/bar.git"
    );
    assert_eq!(
        parsed.render("sshurl", false, false),
        "git+ssh://git@bitbucket.org/foo/bar.git"
    );
    assert_eq!(parsed.edit(""), "https://bitbucket.org/foo/bar");
    assert_eq!(
        parsed.edit("/lib/index.js"),
        "https://bitbucket.org/foo/bar/src/HEAD/lib/index.js?mode=edit"
    );
    assert_eq!(parsed.browse(None, None), "https://bitbucket.org/foo/bar");
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), None),
        "https://bitbucket.org/foo/bar/src/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), Some("L100")),
        "https://bitbucket.org/foo/bar/src/HEAD/lib/index.js#l100"
    );
    assert_eq!(parsed.docs(), "https://bitbucket.org/foo/bar#readme");
    assert_eq!(
        parsed.render("https", false, false),
        "git+https://bitbucket.org/foo/bar.git"
    );
    assert_eq!(parsed.render("shortcut", false, false), "bitbucket:foo/bar");
    assert_eq!(parsed.repository_path(), "foo/bar");
    assert_eq!(
        parsed.tarball(),
        "https://bitbucket.org/foo/bar/get/HEAD.tar.gz"
    );
    assert_eq!(parsed.file(""), "https://bitbucket.org/foo/bar/raw/HEAD/");
    assert_eq!(
        parsed.file("/lib/index.js"),
        "https://bitbucket.org/foo/bar/raw/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.bugs().as_deref(),
        Some("https://bitbucket.org/foo/bar/issues")
    );
    let overridden = modpkg_hosted_git_info::GitHost {
        committish: Some("fix/bug".into()),
        ..parsed.clone()
    };
    assert_eq!(
        overridden.docs(),
        "https://bitbucket.org/foo/bar/src/fix%2Fbug#readme"
    );
    assert_eq!(parsed.git().as_deref(), None);
    assert_eq!(extra.hash(), "#fix/bug");
    assert_eq!(
        extra.render("https", false, false),
        "git+https://user@bitbucket.org/foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("shortcut", false, false),
        "bitbucket:foo/bar#fix/bug"
    );
    assert_eq!(
        extra.render("ssh", false, false),
        "git@bitbucket.org:foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("sshurl", false, false),
        "git+ssh://git@bitbucket.org/foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.browse(None, None),
        "https://bitbucket.org/foo/bar/src/fix%2Fbug"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), None),
        "https://bitbucket.org/foo/bar/src/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), Some("L200")),
        "https://bitbucket.org/foo/bar/src/fix%2Fbug/lib/index.js#l200"
    );
    assert_eq!(
        extra.docs(),
        "https://bitbucket.org/foo/bar/src/fix%2Fbug#readme"
    );
    assert_eq!(
        extra.file(""),
        "https://bitbucket.org/foo/bar/raw/fix%2Fbug/"
    );
    assert_eq!(
        extra.file("/lib/index.js"),
        "https://bitbucket.org/foo/bar/raw/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.render("sshurl", false, true),
        "git+ssh://git@bitbucket.org/foo/bar.git"
    );
    assert_eq!(
        extra.render("sshurl", true, false),
        "ssh://git@bitbucket.org/foo/bar.git#fix/bug"
    );
}
#[test]
fn gist() {
    let parsed = from_url("git+ssh://gist.github.com/foo/feedbeef").unwrap();
    let extra = from_url("https://user@gist.github.com/foo/feedbeef#fix/bug").unwrap();
    assert_eq!(parsed.representation, "sshurl");
    assert_eq!(parsed.hash(), "");
    assert_eq!(
        parsed.render("ssh", false, false),
        "git@gist.github.com:feedbeef.git"
    );
    assert_eq!(
        parsed.render("sshurl", false, false),
        "git+ssh://git@gist.github.com/feedbeef.git"
    );
    assert_eq!(parsed.edit(""), "https://gist.github.com/foo/feedbeef/edit");
    assert_eq!(
        parsed.edit("/lib/index.js"),
        "https://gist.github.com/foo/feedbeef/edit"
    );
    assert_eq!(
        parsed.browse(None, None),
        "https://gist.github.com/feedbeef"
    );
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), None),
        "https://gist.github.com/feedbeef#file-libindex-js"
    );
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), Some("L100")),
        "https://gist.github.com/feedbeef#file-libindex-js"
    );
    assert_eq!(
        parsed.browse_file("/lib/index.js", None),
        "https://gist.github.com/feedbeef#file-libindex-js"
    );
    assert_eq!(
        parsed.browse_file("/lib/index.js", Some("L100")),
        "https://gist.github.com/feedbeef#file-libindex-js"
    );
    assert_eq!(parsed.docs(), "https://gist.github.com/feedbeef");
    assert_eq!(
        parsed.render("https", false, false),
        "git+https://gist.github.com/feedbeef.git"
    );
    assert_eq!(parsed.render("shortcut", false, false), "gist:feedbeef");
    assert_eq!(parsed.repository_path(), "feedbeef");
    assert_eq!(
        parsed.tarball(),
        "https://codeload.github.com/gist/feedbeef/tar.gz/HEAD"
    );
    assert_eq!(
        parsed.file(""),
        "https://gist.githubusercontent.com/foo/feedbeef/raw/"
    );
    assert_eq!(
        parsed.file("/lib/index.js"),
        "https://gist.githubusercontent.com/foo/feedbeef/raw/lib/index.js"
    );
    assert_eq!(
        parsed.git().as_deref(),
        Some("git://gist.github.com/feedbeef.git")
    );
    assert_eq!(
        parsed.bugs().as_deref(),
        Some("https://gist.github.com/feedbeef")
    );
    let overridden = modpkg_hosted_git_info::GitHost {
        committish: Some("fix/bug".into()),
        ..parsed.clone()
    };
    assert_eq!(
        overridden.render("ssh", false, false),
        "git@gist.github.com:feedbeef.git#fix/bug"
    );
    assert_eq!(extra.hash(), "#fix/bug");
    assert_eq!(
        extra.render("https", false, false),
        "git+https://gist.github.com/feedbeef.git#fix/bug"
    );
    assert_eq!(
        extra.render("shortcut", false, false),
        "gist:feedbeef#fix/bug"
    );
    assert_eq!(
        extra.render("ssh", false, false),
        "git@gist.github.com:feedbeef.git#fix/bug"
    );
    assert_eq!(
        extra.render("sshurl", false, false),
        "git+ssh://git@gist.github.com/feedbeef.git#fix/bug"
    );
    assert_eq!(
        extra.browse(None, None),
        "https://gist.github.com/feedbeef/fix%2Fbug"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), None),
        "https://gist.github.com/feedbeef/fix%2Fbug#file-libindex-js"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), Some("L200")),
        "https://gist.github.com/feedbeef/fix%2Fbug#file-libindex-js"
    );
    assert_eq!(extra.docs(), "https://gist.github.com/feedbeef/fix%2Fbug");
    assert_eq!(
        extra.file(""),
        "https://gist.githubusercontent.com/foo/feedbeef/raw/fix%2Fbug/"
    );
    assert_eq!(
        extra.file("/lib/index.js"),
        "https://gist.githubusercontent.com/foo/feedbeef/raw/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.tarball(),
        "https://codeload.github.com/gist/feedbeef/tar.gz/fix%2Fbug"
    );
    assert_eq!(
        extra.render("sshurl", false, true),
        "git+ssh://git@gist.github.com/feedbeef.git"
    );
    assert_eq!(
        extra.render("sshurl", true, false),
        "ssh://git@gist.github.com/feedbeef.git#fix/bug"
    );
}
#[test]
fn sourcehut() {
    let parsed = from_url("git+ssh://git.sr.ht/~foo/bar").unwrap();
    let extra = from_url("https://@git.sr.ht/~foo/bar#fix/bug").unwrap();
    assert_eq!(parsed.representation, "sshurl");
    assert_eq!(parsed.hash(), "");
    assert_eq!(
        parsed.render("ssh", false, false),
        "git@git.sr.ht:~foo/bar.git"
    );
    assert_eq!(
        parsed.render("sshurl", false, false),
        "git+ssh://git@git.sr.ht/~foo/bar.git"
    );
    assert_eq!(parsed.edit("/lib/index.js"), "https://git.sr.ht/~foo/bar");
    assert_eq!(parsed.edit(""), "https://git.sr.ht/~foo/bar");
    assert_eq!(parsed.browse(None, None), "https://git.sr.ht/~foo/bar");
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), None),
        "https://git.sr.ht/~foo/bar/tree/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), Some("L100")),
        "https://git.sr.ht/~foo/bar/tree/HEAD/lib/index.js#l100"
    );
    assert_eq!(parsed.docs(), "https://git.sr.ht/~foo/bar#readme");
    assert_eq!(
        parsed.render("https", false, false),
        "https://git.sr.ht/~foo/bar"
    );
    assert_eq!(
        parsed.render("shortcut", false, false),
        "sourcehut:~foo/bar"
    );
    assert_eq!(parsed.repository_path(), "~foo/bar");
    assert_eq!(
        parsed.tarball(),
        "https://git.sr.ht/~foo/bar/archive/HEAD.tar.gz"
    );
    assert_eq!(parsed.file(""), "https://git.sr.ht/~foo/bar/blob/HEAD/");
    assert_eq!(
        parsed.file("/lib/index.js"),
        "https://git.sr.ht/~foo/bar/blob/HEAD/lib/index.js"
    );
    assert_eq!(parsed.bugs().as_deref(), None);
    let overridden = modpkg_hosted_git_info::GitHost {
        committish: Some("fix/bug".into()),
        ..parsed.clone()
    };
    assert_eq!(
        overridden.docs(),
        "https://git.sr.ht/~foo/bar/tree/fix%2Fbug#readme"
    );
    assert_eq!(parsed.git().as_deref(), None);
    assert_eq!(extra.hash(), "#fix/bug");
    assert_eq!(
        extra.render("https", false, false),
        "https://git.sr.ht/~foo/bar#fix/bug"
    );
    assert_eq!(
        extra.render("shortcut", false, false),
        "sourcehut:~foo/bar#fix/bug"
    );
    assert_eq!(
        extra.render("ssh", false, false),
        "git@git.sr.ht:~foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("sshurl", false, false),
        "git+ssh://git@git.sr.ht/~foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.browse(None, None),
        "https://git.sr.ht/~foo/bar/tree/fix%2Fbug"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), None),
        "https://git.sr.ht/~foo/bar/tree/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), Some("L200")),
        "https://git.sr.ht/~foo/bar/tree/fix%2Fbug/lib/index.js#l200"
    );
    assert_eq!(
        extra.docs(),
        "https://git.sr.ht/~foo/bar/tree/fix%2Fbug#readme"
    );
    assert_eq!(extra.file(""), "https://git.sr.ht/~foo/bar/blob/fix%2Fbug/");
    assert_eq!(
        extra.file("/lib/index.js"),
        "https://git.sr.ht/~foo/bar/blob/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.render("sshurl", false, true),
        "git+ssh://git@git.sr.ht/~foo/bar.git"
    );
    assert_eq!(
        extra.render("sshurl", true, false),
        "ssh://git@git.sr.ht/~foo/bar.git#fix/bug"
    );
}
#[test]
fn gitlab() {
    let parsed = from_url("git+ssh://gitlab.com/foo/bar").unwrap();
    let extra = from_url("https://user@gitlab.com/foo/bar#fix/bug").unwrap();
    let subgroup_parsed = from_url("git+ssh://gitlab.com/foo/bar/baz").unwrap();
    assert_eq!(parsed.representation, "sshurl");
    assert_eq!(parsed.hash(), "");
    assert_eq!(
        parsed.render("ssh", false, false),
        "git@gitlab.com:foo/bar.git"
    );
    assert_eq!(
        parsed.render("sshurl", false, false),
        "git+ssh://git@gitlab.com/foo/bar.git"
    );
    assert_eq!(parsed.edit(""), "https://gitlab.com/foo/bar");
    assert_eq!(
        parsed.edit("/lib/index.js"),
        "https://gitlab.com/foo/bar/-/edit/HEAD/lib/index.js"
    );
    assert_eq!(parsed.browse(None, None), "https://gitlab.com/foo/bar");
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), None),
        "https://gitlab.com/foo/bar/tree/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.browse(Some("/lib/index.js"), Some("L100")),
        "https://gitlab.com/foo/bar/tree/HEAD/lib/index.js#l100"
    );
    assert_eq!(parsed.docs(), "https://gitlab.com/foo/bar#readme");
    assert_eq!(
        parsed.render("https", false, false),
        "git+https://gitlab.com/foo/bar.git"
    );
    assert_eq!(parsed.render("shortcut", false, false), "gitlab:foo/bar");
    assert_eq!(parsed.repository_path(), "foo/bar");
    assert_eq!(
        parsed.tarball(),
        "https://gitlab.com/api/v4/projects/foo%2Fbar/repository/archive.tar.gz?sha=HEAD"
    );
    assert_eq!(parsed.file(""), "https://gitlab.com/foo/bar/raw/HEAD/");
    assert_eq!(
        parsed.file("/lib/index.js"),
        "https://gitlab.com/foo/bar/raw/HEAD/lib/index.js"
    );
    assert_eq!(
        parsed.bugs().as_deref(),
        Some("https://gitlab.com/foo/bar/issues")
    );
    assert_eq!(parsed.git().as_deref(), None);
    let overridden = modpkg_hosted_git_info::GitHost {
        committish: Some("fix/bug".into()),
        ..parsed.clone()
    };
    assert_eq!(
        overridden.docs(),
        "https://gitlab.com/foo/bar/tree/fix%2Fbug#readme"
    );
    assert_eq!(extra.hash(), "#fix/bug");
    assert_eq!(
        extra.render("https", false, false),
        "git+https://user@gitlab.com/foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("shortcut", false, false),
        "gitlab:foo/bar#fix/bug"
    );
    assert_eq!(
        extra.render("ssh", false, false),
        "git@gitlab.com:foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.render("sshurl", false, false),
        "git+ssh://git@gitlab.com/foo/bar.git#fix/bug"
    );
    assert_eq!(
        extra.browse(None, None),
        "https://gitlab.com/foo/bar/tree/fix%2Fbug"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), None),
        "https://gitlab.com/foo/bar/tree/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.browse(Some("/lib/index.js"), Some("L200")),
        "https://gitlab.com/foo/bar/tree/fix%2Fbug/lib/index.js#l200"
    );
    assert_eq!(
        extra.docs(),
        "https://gitlab.com/foo/bar/tree/fix%2Fbug#readme"
    );
    assert_eq!(extra.file(""), "https://gitlab.com/foo/bar/raw/fix%2Fbug/");
    assert_eq!(
        extra.file("/lib/index.js"),
        "https://gitlab.com/foo/bar/raw/fix%2Fbug/lib/index.js"
    );
    assert_eq!(
        extra.tarball(),
        "https://gitlab.com/api/v4/projects/foo%2Fbar/repository/archive.tar.gz?sha=fix%2Fbug"
    );
    assert_eq!(
        subgroup_parsed.tarball(),
        "https://gitlab.com/api/v4/projects/foo%2Fbar%2Fbaz/repository/archive.tar.gz?sha=HEAD"
    );
    assert_eq!(
        extra.render("sshurl", false, true),
        "git+ssh://git@gitlab.com/foo/bar.git"
    );
    assert_eq!(
        extra.render("sshurl", true, false),
        "ssh://git@gitlab.com/foo/bar.git#fix/bug"
    );
}
use modpkg_hosted_git_info::{Repository, from_manifest as repository};
use serde_json::json;

#[test]
fn file_urls() {
    assert_eq!(
        repository(&json!({"name":"foo","repository":{"url":"file:///path/dot.git"}})),
        Ok(None)
    );
}

#[test]
fn from_manifest() {
    for manifest in [json!(null), json!(false)] {
        assert_eq!(repository(&manifest), Ok(None));
    }
    for (raw, expected) in [
        ("https://nope.com", "https://nope.com/"),
        ("http://nope.com", "https://nope.com/"),
        ("git+http://nope.com", "http://nope.com"),
        (
            "https://user:password@nope.com/a.git?token=redacted",
            "https://nope.com/a",
        ),
    ] {
        assert_eq!(
            repository(&json!({"repository":{"url":raw}})),
            Ok(Some(Repository::Other(expected.to_owned())))
        );
    }
    assert_eq!(repository(&json!({"repository":{"url":"#"}})), Ok(None));
    assert!(repository(&json!({"repository":42})).is_err());
    for host in ["github.com", "gitlab.com"] {
        let url = format!("git+ssh://{host}/foo/bar.git");
        for repo in [
            json!(url),
            json!({"type":"git","url":url}),
            json!({"type":"git","url":url,"directory":"packages/foo"}),
        ] {
            let Some(Repository::Hosted(info)) =
                repository(&json!({"name":"foo","repository":repo})).unwrap()
            else {
                panic!("expected hosted repo")
            };
            let directory = repo["directory"].as_str();
            let path = if directory.is_some() {
                "/tree/HEAD/packages/foo"
            } else {
                ""
            };
            assert_eq!(
                info.browse(directory, None),
                format!("https://{host}/foo/bar{path}")
            );
        }
    }
}

// test/localhost.js
#[test]
fn supports_extensions() {
    use modpkg_hosted_git_info::{Coordinates, Host, HostRegistry};
    let mut hosts = HostRegistry::default();
    hosts.add_host(Host {
        provider: "localhost",
        domain: "localhost",
        protocols: &["git"],
        extract: |url| {
            let mut path = url.path_segments()?;
            Some(Coordinates {
                user: Some(path.next()?.into()),
                project: path.next()?.into(),
                committish: url.fragment().map(str::to_owned),
            })
        },
    });
    for (arg, kind) in [
        ("git://localhost:12345/foo/bar", "git"),
        ("localhost:foo/bar", "shortcut"),
    ] {
        let host = hosts.from_url(arg).unwrap();
        assert_eq!(host.provider, "localhost");
        assert_eq!(host.representation, kind);
        assert_eq!(host.user.as_deref(), Some("foo"));
        assert_eq!(host.project, "bar");
        assert!(from_url(arg).is_none());
    }
    assert!(hosts.from_url("https://localhost/foo/bar").is_none());
    assert_eq!(hosts.from_url("foo/bar"), from_url("foo/bar"));
}
