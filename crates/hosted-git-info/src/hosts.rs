pub const HOSTS: [(&str, &str); 5] = [
    ("github", "github.com"),
    ("gitlab", "gitlab.com"),
    ("bitbucket", "bitbucket.org"),
    ("gist", "gist.github.com"),
    ("sourcehut", "git.sr.ht"),
];

pub fn supports(host: &str, scheme: &str) -> bool {
    match scheme {
        "git+ssh" | "https" => true,
        "git+https" | "ssh" => host != "sourcehut",
        "git" => matches!(host, "github" | "gist"),
        "http" => host == "github",
        _ => false,
    }
}

pub fn extract<'a>(
    host: &str,
    path: &'a str,
    fragment: &'a str,
) -> Option<(Option<&'a str>, &'a str, &'a str)> {
    let mut iter = path.split('/');
    let user = iter.next()?;
    let project = iter.next().unwrap_or_default();
    let aux = iter.next().unwrap_or_default();
    match host {
        "gitlab" => {
            if path.contains("/-/") || path.contains("/archive.tar.gz") {
                return None;
            }
            let (user, project) = path.rsplit_once('/')?;
            Some((Some(user), project, fragment))
        }
        // decodeURIComponent(undefined) yields "undefined" for a missing
        // fifth segment. A trailing slash supplies an empty segment instead.
        "github" if aux == "tree" => {
            let revision = iter.next().unwrap_or("undefined");
            Some((Some(user), project, revision))
        }
        "github" if !aux.is_empty() => None,
        "gist" if aux == "raw" => None,
        "gist" if project.is_empty() => Some((None, user, fragment)),
        "bitbucket" if aux == "get" => None,
        "sourcehut" if aux == "archive" => None,
        _ => Some((Some(user), project, fragment)),
    }
}

// npm/hosted-git-info v10.1.1 test/github.js "valid urls parse properly",
// extended to distinguish an absent tree revision from an empty one.
#[test]
fn github_tree_urls_take_the_revision_from_the_path() {
    for (suffix, revision) in [
        ("tree/branch", Some("branch")),
        ("tree/fix%2Fbug#other", Some("fix/bug")),
        ("tree", Some("undefined")),
        ("tree#other", Some("undefined")),
        ("tree/", None),
        ("tree/#other", None),
    ] {
        let url = format!("https://github.com/foo/bar/{suffix}");
        let parsed = crate::from_url(&url).unwrap();
        assert_eq!(parsed.user.as_deref(), Some("foo"));
        assert_eq!(parsed.project, "bar");
        assert_eq!(parsed.committish.as_deref(), revision, "{url}");
    }
}
