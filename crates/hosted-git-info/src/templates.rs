//! URL templates and hash formatting from hosted-git-info/lib/hosts.js.
use crate::GitHost;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

fn encode(value: &str) -> String {
    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    utf8_percent_encode(value, ESCAPE).to_string()
}

fn fragment(text: &str) -> String {
    let mut result = String::new();
    let mut separator = false;
    // hosts.js lowercases before applying its ASCII word-character check.
    let letters = text.chars().flat_map(char::to_lowercase);
    for c in letters.filter(|c| *c != '/') {
        if c.is_ascii_alphanumeric() || c == '_' {
            if separator {
                result.push('-');
            }
            result.push(c);
            separator = false;
        } else {
            separator = !result.is_empty();
        }
    }
    result
}

impl GitHost {
    fn web_base(&self) -> String {
        format!("https://{}/{}", self.domain, self.path())
    }
    fn revision(&self) -> String {
        encode(self.reference().unwrap_or("HEAD"))
    }
    fn tree(&self) -> &str {
        if self.provider == "bitbucket" {
            "src"
        } else {
            "tree"
        }
    }
    fn suffix(&self) -> String {
        self.reference().map_or_else(String::new, |c| {
            if self.provider == "gist" {
                format!("/{}", encode(c))
            } else {
                format!("/{}/{}", self.tree(), encode(c))
            }
        })
    }
    pub fn hash(&self) -> String {
        self.reference()
            .map_or_else(String::new, |v| format!("#{v}"))
    }
    pub fn repository_path(&self) -> String {
        format!("{}{}", self.path(), self.hash())
    }
    pub fn git(&self) -> Option<String> {
        matches!(self.provider, "github" | "gist").then(|| self.render("git", false, false))
    }
    pub fn browse(&self, path: Option<&str>, anchor: Option<&str>) -> String {
        self.browse_path(path, anchor, self.tree())
    }
    pub fn browse_file(&self, path: &str, anchor: Option<&str>) -> String {
        self.browse_path(
            Some(path),
            anchor,
            if self.provider == "github" {
                "blob"
            } else {
                self.tree()
            },
        )
    }
    fn browse_path(&self, path: Option<&str>, anchor: Option<&str>, kind: &str) -> String {
        let base = self.web_base();
        let Some(path) = path else {
            return base + &self.suffix();
        };
        let path = path.strip_prefix('/').unwrap_or(path);
        if self.provider == "gist" {
            let mut result = base + &self.suffix();
            if !path.is_empty() {
                result.push_str("#file-");
                result.push_str(&fragment(path));
            }
            return result;
        }
        let mut result = format!("{base}/{kind}/{}/{path}", self.revision());
        let anchor = fragment(anchor.unwrap_or(""));
        if !anchor.is_empty() {
            result.push('#');
            result.push_str(&anchor);
        }
        result
    }
    pub fn docs(&self) -> String {
        let mut url = self.browse(None, None);
        if self.provider != "gist" {
            url.push_str("#readme");
        }
        url
    }
    pub fn bugs(&self) -> Option<String> {
        match self.provider {
            "gist" => Some(self.web_base()),
            "sourcehut" => None,
            _ => Some(self.web_base() + "/issues"),
        }
    }
    pub fn edit(&self, path: &str) -> String {
        let path = path.strip_prefix('/').unwrap_or(path);
        let base = self.web_base();
        let rev = self.revision();
        match self.provider {
            "gist" => format!(
                "https://{}/{}/{}{}/edit",
                self.domain,
                self.user.as_deref().unwrap_or("null"),
                self.project,
                self.suffix()
            ),
            _ if path.is_empty() => base,
            "github" => format!("{base}/edit/{rev}/{path}"),
            "gitlab" => format!("{base}/-/edit/{rev}/{path}"),
            "bitbucket" => format!("{base}/src/{rev}/{path}?mode=edit"),
            _ => base,
        }
    }
    pub fn tarball(&self) -> String {
        let rev = self.revision();
        let path = self.path();
        match self.provider {
            "gist" => format!("https://codeload.github.com/gist/{path}/tar.gz/{rev}"),
            "github" => format!("https://codeload.github.com/{path}/tar.gz/{rev}"),
            "gitlab" => format!(
                "https://gitlab.com/api/v4/projects/{}/repository/archive.tar.gz?sha={rev}",
                encode(&path)
            ),
            "bitbucket" => format!("{}/get/{rev}.tar.gz", self.web_base()),
            _ => format!("{}/archive/{rev}.tar.gz", self.web_base()),
        }
    }
    /// As in the upstream GitHub template, this can include URL credentials.
    pub fn file(&self, path: &str) -> String {
        let path = path.strip_prefix('/').unwrap_or(path);
        let rev = self.revision();
        match self.provider {
            "github" => format!(
                "https://{}raw.githubusercontent.com/{}/{rev}/{path}",
                self.auth
                    .as_ref()
                    .map_or_else(String::new, |a| format!("{a}@")),
                self.path()
            ),
            "gist" => format!(
                "https://gist.githubusercontent.com/{}/{}/raw{}/{path}",
                self.user.as_deref().unwrap_or("null"),
                self.project,
                self.suffix()
            ),
            "sourcehut" => format!("{}/blob/{rev}/{path}", self.web_base()),
            _ => format!("{}/raw/{rev}/{path}", self.web_base()),
        }
    }
}

// npm/hosted-git-info v10.1.1 lib/index.js hash and lib/hosts.js
// maybeJoin, maybeEncode and the revision fallback in URL templates.
#[test]
fn empty_committish_omits_suffixes_and_uses_head_for_files() {
    for spec in ["github:a/b", "gist:abc"] {
        let plain = crate::from_url(spec).unwrap();
        let mut empty = plain.clone();
        empty.committish = Some(String::new());
        assert_eq!(empty.hash(), "");
        assert_eq!(empty.to_string(), spec);
        assert_eq!(empty.docs(), plain.docs());
        assert_eq!(empty.browse(None, None), plain.browse(None, None));
        assert_eq!(empty.file("a"), plain.file("a"));
        assert!(empty.tarball().ends_with("/tar.gz/HEAD"));
        let ssh = plain.render("ssh", false, false);
        assert_eq!(empty.render("ssh", false, false), ssh);
    }
}

// npm/hosted-git-info v10.1.1 test/github.js browseFile('/lib/index.js',
// 'L100') and lib/hosts.js formatHashFragment, including gist filenames.
#[test]
fn browse_fragments_lowercase_before_matching_ascii_words() {
    let github = crate::from_url("foo/bar").unwrap();
    let gist = crate::from_url("gist:123abc").unwrap();
    for (input, expected) in [
        ("L100", "l100"),
        ("\u{212a}elvin", "kelvin"),
        ("\u{130}stanbul/\u{212a}it", "i-stanbulkit"),
        ("Read/Me!", "readme"),
    ] {
        let file = github.browse_file("/lib/index.js", Some(input));
        let base = "https://github.com/foo/bar/blob/HEAD/lib/index.js";
        assert_eq!(file, format!("{base}#{expected}"));
        let file = gist.browse(Some(input), None);
        assert_eq!(
            file,
            format!("https://gist.github.com/123abc#file-{expected}")
        );
    }
}
