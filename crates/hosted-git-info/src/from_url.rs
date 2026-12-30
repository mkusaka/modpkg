use crate::{
    GitHost,
    hosts::{HOSTS, extract, supports},
    parse_url::parse_host_url,
};
use percent_encoding::percent_decode_str;

fn decode(input: &str) -> Option<String> {
    if !input.contains('%') {
        return Some(input.to_owned());
    }
    for (i, _) in input.match_indices('%') {
        if !input
            .as_bytes()
            .get(i + 1..i + 3)?
            .iter()
            .all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    percent_decode_str(input)
        .decode_utf8()
        .ok()
        .map(|s| s.into_owned())
}

fn is_github_shorthand(base: &str, hash: &str) -> bool {
    // lib/from-url.js looks for the first slash anywhere, but only the
    // second slash before the fragment can prevent shorthand recognition.
    let mut slashes = base.matches('/');
    if slashes.next().is_none() && !hash.contains('/') {
        return false;
    }
    // JavaScript /\s/ includes BOM but excludes NEXT LINE.
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    !base.starts_with(['.', '/'])
        && !base.ends_with('/')
        && !base.contains(['@', ':'])
        && !base.contains(space)
        && slashes.next().is_none()
}

pub fn from_url(input: &str) -> Option<GitHost> {
    let (base, hash) = input.split_at(input.find('#').unwrap_or(input.len()));
    // Most npm registry selectors cannot specify a host. Shortcuts need
    // a slash or a colon, bare SSH needs @, and URL schemes need a colon.
    if !base.contains(['/', ':', '@']) && !hash.contains('/') {
        return None;
    }
    let shortcut = if is_github_shorthand(base, hash) {
        Some(("github", base))
    } else {
        base.split_once(':')
    };
    if let Some((prefix, path)) = shortcut
        && let Some(&(provider, domain)) = HOSTS
            .iter()
            .find(|(key, _)| prefix.eq_ignore_ascii_case(key))
    {
        if prefix == provider || path.starts_with("//") {
            return shortcut_host(path, hash, provider, domain);
        }
        // correctProtocol only knows lowercase shortcuts. Without an @
        // it inserts // before URL parsing folds the protocol to lowercase.
        if !input.contains('@') {
            return shortcut_host(&format!("//{path}"), hash, provider, domain);
        }
    }
    let url = parse_host_url(input)?;
    let hostname = url.host_str()?;
    let hostname = hostname.strip_prefix("www.").unwrap_or(hostname);
    let &(provider, domain) = HOSTS.iter().find(|(_, domain)| *domain == hostname)?;
    if !supports(provider, url.scheme()) {
        return None;
    }
    let representation = match url.scheme() {
        "git+ssh" | "ssh" => "sshurl",
        "git" => "git",
        "http" => "http",
        _ => "https",
    };
    let auth =
        if representation == "sshurl" || url.username().is_empty() && url.password().is_none() {
            None
        } else if let Some(password) = url.password() {
            Some(format!("{}:{password}", url.username()))
        } else {
            Some(url.username().to_owned())
        };
    let (user, project, reference) = extract(
        provider,
        url.path().strip_prefix('/')?,
        url.fragment().unwrap_or_default(),
    )?;
    let project = project.strip_suffix(".git").unwrap_or(project);
    if user == Some("") || project.is_empty() {
        return None;
    }
    Some(GitHost {
        provider,
        domain,
        representation,
        auth,
        user: match user {
            Some(u) => Some(decode(u)?),
            None => None,
        },
        project: decode(project)?,
        committish: Some(decode(reference)?).filter(|s| !s.is_empty()),
    })
}

/// An application-local extension registry. Adding a custom host must not
/// change the hosts trusted by unrelated callers in the same process.
#[derive(Default)]
pub struct HostRegistry {
    hosts: Vec<Host>,
}

pub struct Host {
    pub provider: &'static str,
    pub domain: &'static str,
    pub protocols: &'static [&'static str],
    pub extract: fn(&url::Url) -> Option<Coordinates>,
}

pub struct Coordinates {
    pub user: Option<String>,
    pub project: String,
    pub committish: Option<String>,
}

impl HostRegistry {
    pub fn add_host(&mut self, host: Host) {
        self.hosts.push(host);
    }

    pub fn from_url(&self, input: &str) -> Option<GitHost> {
        let (base, hash) = input.split_at(input.find('#').unwrap_or(input.len()));
        if let Some((prefix, path)) = base.split_once(':')
            && let Some(host) = self.hosts.iter().rev().find(|h| prefix == h.provider)
        {
            return shortcut_host(path, hash, host.provider, host.domain);
        }
        if !base.contains(':') {
            return from_url(input);
        }
        let url = parse_host_url(input)?;
        let hostname = url.host_str().unwrap_or("");
        let Some(host) = self.hosts.iter().rev().find(|h| h.domain == hostname) else {
            return from_url(input);
        };
        if !host.protocols.contains(&url.scheme()) {
            return None;
        }
        let fields = (host.extract)(&url)?;
        let representation = match url.scheme() {
            "git" => "git",
            "ssh" | "git+ssh" => "sshurl",
            "https" | "git+https" => "https",
            "http" => "http",
            _ => return None,
        };
        Some(GitHost {
            provider: host.provider,
            domain: host.domain,
            user: fields.user,
            project: fields.project,
            committish: fields.committish,
            representation,
            auth: None,
        })
    }
}

fn shortcut_host(
    path: &str,
    hash: &str,
    provider: &'static str,
    domain: &'static str,
) -> Option<GitHost> {
    // hosted-git-info reads URL.pathname, not the query. Split before
    // decoding so an escaped question mark stays part of the project.
    // A leading slash selects hierarchical URL parsing. In particular the
    // authority of github://host/user/project is not part of the owner.
    // Ordinary github:user/project shortcuts have opaque paths.
    // The URL parser drops literal tabs, newlines and trailing C0 characters
    // before URI decoding. Keep the hash even when the fragment is empty:
    // whitespace immediately before it still belongs to the path.
    let parsed;
    let special = path.starts_with('/') || path.bytes().chain(hash.bytes()).any(|b| b <= b' ');
    let (path, fragment) = if special {
        parsed = url::Url::parse(&format!("{provider}:{path}{hash}")).ok()?;
        (parsed.path(), parsed.fragment().unwrap_or_default())
    } else {
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        (path, hash.strip_prefix('#').unwrap_or_default())
    };
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.split_once('@').map_or(path, |(_, s)| s);
    let (user, project) = match path.rsplit_once('/') {
        Some((u, p)) => (Some(decode(u)?).filter(|s| !s.is_empty()), p),
        None => (None, path),
    };
    let mut project = decode(project)?;
    if project.ends_with(".git") {
        project.truncate(project.len() - ".git".len());
    }
    Some(GitHost {
        provider,
        domain,
        user,
        project,
        committish: Some(decode(fragment)?).filter(|s| !s.is_empty()),
        auth: None,
        representation: "shortcut",
    })
}

// npm/hosted-git-info v10.1.1 lib/from-url.js and test/github.js
// "valid urls parse properly", including the bare SSH fallback.
#[test]
fn registry_selectors_skip_host_parsing_but_keep_shorthand_and_ssh() {
    for input in ["*", "^4", "pkg#semver:^2", "github.com/user/pkg"] {
        assert!(from_url(input).is_none(), "{input}");
    }
    for input in [
        "org/pkg",
        "github:org/pkg",
        "git@github.com/org/pkg",
        "git@github.com:org/pkg",
        "org/pkg#semver:^1",
    ] {
        let host = from_url(input).unwrap();
        assert_eq!(host.user.as_deref(), Some("org"));
        assert_eq!(host.project, "pkg");
    }
}

// npm/hosted-git-info v10.1.1 test/github.js "extreme shorthand",
// extended to the firstSlash and secondSlashOnlyAfterHash boundaries.
#[test]
fn shorthand_can_have_its_first_slash_in_the_fragment() {
    let reference = "lk/br@nch.t#st:^1.0.0-pre.4";
    for (base, user) in [("foo/bar", Some("foo")), ("bar", None)] {
        let host = from_url(&format!("{base}#{reference}")).unwrap();
        assert_eq!(host.user.as_deref(), user);
        assert_eq!(host.project, "bar");
        assert_eq!(host.committish.as_deref(), Some(reference));
        assert_eq!(host.representation, "shortcut");
    }
    let host = from_url("bar.git#one/two/three").unwrap();
    assert_eq!(host.to_string(), "github:null/bar#one/two/three");
    for input in ["bar#one", "foo/#a/b", "./bar#a/b", "a/b/c#d/e"] {
        assert!(from_url(input).is_none(), "{input}");
    }
}

// npm/hosted-git-info v10.1.1 lib/from-url.js, decodeURIComponent
// runs before stripping exactly one case-sensitive shortcut suffix.
#[test]
fn shortcuts_decode_before_removing_the_git_suffix() {
    for (input, project) in [
        ("github:org/p%2Egit", "p"),
        ("org/p.git.git", "p.git"),
        ("org/p.GIT", "p.GIT"),
        ("org/p%25", "p%"),
        ("org/倉庫.git", "倉庫"),
    ] {
        assert_eq!(from_url(input).unwrap().project, project);
    }
    for input in ["org/p%FF", "org/p%G0", "org/p%"] {
        assert!(from_url(input).is_none());
    }
}

// npm/hosted-git-info v10.1.1 lib/from-url.js, gitHostShortcut pathname.
#[test]
fn hierarchical_shortcuts_exclude_the_authority_and_normalize_dot_segments() {
    assert!(from_url("UNKNOWN://host/org/thing").is_none());
    for (input, expected) in [
        ("github://owner/project", "github:null/project"),
        ("github://host/org/pkg.git?x#tag", "github:org/pkg#tag"),
        ("github:/org/group/../pkg", "github:org/pkg"),
        ("github:org/group/../pkg", "github:org/group/../pkg"),
        ("github:///org/project", "github:org/project"),
        ("github:////org/project", "github:/org/project"),
        ("gitlab://host/org/pkg", "gitlab:org/pkg"),
        // v10.1.1 test/github.js "valid urls parse properly", extended
        // to the explicit-protocol branch of lib/parse-url.js.
        ("GITHUB://host/org/thing", "github:org/thing"),
        ("GitHub:///org/thing#v1", "github:org/thing#v1"),
        ("GITLAB://host/nested/dir/repo", "gitlab:nested/dir/repo"),
        ("github:/org/a%3Fb.git?x#ref", "github:org/a?b#ref"),
    ] {
        let host = from_url(input).unwrap();
        assert_eq!(host.to_string(), expected, "{input}");
        assert_eq!(host.representation, "shortcut");
        assert!(host.auth.is_none());
        assert!(host.fetch_spec().is_none());
    }
}

// npm/hosted-git-info v10.1.1 lib/parse-url.js correctProtocol,
// followed by the shortcut lookup in lib/from-url.js.
#[test]
fn mixed_case_shortcuts_are_repaired_before_parsing() {
    for (input, expected) in [
        ("github:org/pkg", "github:org/pkg"),
        ("GITHUB:org/pkg", "github:null/pkg"),
        ("GitHub:/org/pkg", "github:org/pkg"),
        ("GitLab:org/group/repo", "gitlab:group/repo"),
        ("GIST:org/1234", "gist:1234"),
        ("SOURCEHUT:~org/foo", "sourcehut:null/foo"),
    ] {
        assert_eq!(from_url(input).unwrap().to_string(), expected, "{input}");
    }
}

// npm/hosted-git-info v10.1.1 lib/parse-url.js and lib/from-url.js.
#[test]
fn shortcut_url_whitespace_is_processed_before_decoding() {
    for (input, project, reference) in [
        ("github:org/p\tkg#ma\nin", "pkg", Some("main")),
        ("org/pkg#feature\tbranch", "pkg", Some("featurebranch")),
        ("github:org/pkg#main  ", "pkg", Some("main")),
        ("github:org/pkg #main", "pkg ", Some("main")),
        ("github://host/org/pkg #ref", "pkg ", Some("ref")),
        ("github:org/pkg  ", "pkg", None),
        ("github:org/pkg #", "pkg ", None),
        ("github:org/pkg#feature%20", "pkg", Some("feature ")),
        ("github:org/p%09kg#main%0A", "p\tkg", Some("main\n")),
    ] {
        let host = from_url(input).unwrap();
        assert_eq!(host.project, project, "{input}");
        assert_eq!(host.committish.as_deref(), reference, "{input}");
    }
}

// npm/hosted-git-info v10.1.1 test/github.js shorthand and shortcuts,
// extended with queries as parsed by lib/from-url.js.
#[test]
fn shortcut_coordinates_ignore_queries_but_keep_encoded_delimiters() {
    for input in [
        "foo/bar.git?tab=readme#feature%2Fone",
        "github:foo/bar.git?tab=readme#feature%2Fone",
        "github:foo/bar?path=other/file#feature%2Fone",
    ] {
        let host = from_url(input).unwrap();
        assert_eq!(host.user.as_deref(), Some("foo"));
        assert_eq!(host.project, "bar");
        assert_eq!(host.committish.as_deref(), Some("feature/one"));
        assert_eq!(host.to_string(), "github:foo/bar#feature/one");
    }
    let host = from_url("github:foo/bar%3Fquery#ref?literal").unwrap();
    assert_eq!(host.project, "bar?query");
    assert_eq!(host.committish.as_deref(), Some("ref?literal"));
}

// npm/hosted-git-info v10.1.1 test/github.js "foo/bar shorthand but
// with a space in it". Only whitespace before the first hash matters.
#[test]
fn shorthand_checks_ecmascript_whitespace_before_the_fragment() {
    for space in [' ', '\t', '\u{a0}', '\u{feff}'] {
        assert!(from_url(&format!("foo/b{space}ar")).is_none());
    }
    let host = from_url("foo/bar\u{85}#ref\u{feff}one").unwrap();
    assert_eq!(host.project, "bar\u{85}");
    assert_eq!(host.committish.as_deref(), Some("ref\u{feff}one"));
}
