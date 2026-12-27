//! Registry, git, and file policy matching from lib/script-allowed.js.
//! Never infer registry identity from a dependency's package.json.
use modpkg_node_semver::SemVer;
use modpkg_npm_package_arg::{npa, Kind};
use serde_json::Value;
use std::path::Path;

pub fn version_from_tgz(resolved: &str) -> Option<(String, &str)> {
    let path = resolved
        .strip_prefix("https://")
        .or_else(|| resolved.strip_prefix("http://"))?;
    if path.contains(['?', '#', '\\']) {
        return None;
    }
    let (authority, path) = path.split_once('/')?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (prefix, base) = path.rsplit_once("/-/")?;
    let prefix = prefix.replace("%2F", "/").replace("%2f", "/");
    let mut parts = prefix.rsplit('/');
    let name = parts.next()?;
    let version = base
        .strip_suffix(".tgz")?
        .strip_prefix(name)?
        .strip_prefix('-')?;
    SemVer::parse(version).ok()?;
    let full = match parts.next() {
        Some(scope) if scope.starts_with('@') => format!("{scope}/{name}"),
        _ => name.to_owned(),
    };
    Some((full, version))
}

// Match explicit Git policies against a locked source, never the name
// declared by the package. Keep non-canonical URLs distinct.
fn git_match(key: &str, resolved: &str) -> bool {
    fn origin(repo: &str) -> Option<String> {
        if let Some(url) = modpkg_hosted_git_info::github_lock_remote(repo) {
            return Some(url);
        }
        let clean;
        let repo = if let Some(raw) = repo.strip_prefix("git+") {
            let mut url = url::Url::parse(raw).ok()?;
            if url.host_str() == Some("github.com")
                && matches!(url.scheme(), "ssh" | "https")
                && url.port().is_none()
                && url.query().is_none()
                && url.password().is_none()
            {
                url.set_username("").ok()?;
                clean = format!("github:{}", url.path().strip_prefix('/')?);
                clean.as_str()
            } else {
                repo
            }
        } else {
            repo
        };
        let github = repo
            .strip_prefix("github:")
            .or_else(|| repo.strip_prefix("git+https://github.com/"))
            .or_else(|| (!repo.contains(':')).then_some(repo));
        if let Some(path) = github {
            let name = path.strip_suffix(".git").unwrap_or(path);
            return modpkg_hosted_git_info::github_lock_remote(&format!(
                "git+ssh://git@github.com/{name}.git"
            ));
        }
        let raw = repo.strip_prefix("git+")?;
        let url = url::Url::parse(raw).ok()?;
        (matches!(url.scheme(), "ssh" | "https")
            && url.password().is_none()
            && url.query().is_none())
        .then(|| raw.to_owned())
    }
    if !resolved.starts_with("git+") {
        return false;
    }
    let (key, prefix) = key
        .split_once('#')
        .map_or((key, None), |(repo, sha)| (repo, Some(sha)));
    let (repo, commit) = resolved.split_once('#').unwrap_or((resolved, ""));
    let Some(expected) = origin(key) else {
        return false;
    };
    if origin(repo).as_ref() != Some(&expected) {
        return false;
    }
    prefix.is_none_or(|short| {
        (7..=40).contains(&short.len())
            && short.bytes().all(|c| c.is_ascii_hexdigit())
            && matches!(commit.len(), 40 | 64)
            && commit.bytes().all(|c| c.is_ascii_hexdigit())
            && commit.starts_with(short)
    })
}

/// Compare both npm's portable saveSpec and its native absolute fetchSpec.
pub fn matches_file(source: &str, save: Option<&str>, fetch: Option<&str>) -> bool {
    save == Some(source)
        || fetch == Some(source)
        || fetch.is_some_and(|path| source.strip_prefix("file:") == Some(path))
}

/// Policy evaluation receives trusted dependency metadata separately from
/// manifest values. This also accepts the serialized Arborist node shape.
pub struct PolicySource<'a> {
    root: &'a Path,
    sources: Vec<&'a str>,
    identity: Option<(String, Option<&'a str>)>,
    registry: bool,
    bundled: bool,
}

fn edge_name(edges: &Value) -> Option<String> {
    edges.as_array()?.iter().find_map(|edge| {
        let spec = modpkg_npm_package_arg::resolve(
            edge["name"].as_str(),
            edge["spec"].as_str()?,
            Path::new("."),
        )
        .ok()?;
        let target = spec.sub_spec.as_deref().unwrap_or(&spec);
        matches!(target.kind, Kind::Tag | Kind::Version | Kind::Range)
            .then(|| target.name.clone())?
    })
}

impl<'a> PolicySource<'a> {
    pub fn from_node(node: &'a Value) -> Self {
        let resolved = node["resolved"].as_str().filter(|s| !s.is_empty());
        let root = node["root"]["path"]
            .as_str()
            .map(Path::new)
            .unwrap_or(Path::new("."));
        let store = node["isInStore"] == true
            || ["path", "realpath"].iter().any(|key| {
                node["root"][key].as_str().is_some_and(|r| {
                    let dir = Path::new(r).join("node_modules/.store");
                    ["path", "realpath"]
                        .iter()
                        .filter_map(|k| node[k].as_str())
                        .any(|p| {
                            Path::new(p)
                                .strip_prefix(&dir)
                                .is_ok_and(|s| !s.as_os_str().is_empty())
                        })
                })
            });
        let links = node["linksIn"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let delegate = store
            && node["edgesIn"].as_array().is_some_and(Vec::is_empty)
            && !links.is_empty()
            && links
                .iter()
                .all(|link| link["isRegistryDependency"] == true);
        let registry = node["isRegistryDependency"].as_bool().map_or_else(
            || {
                resolved.map_or_else(
                    || node["version"].as_str().is_some_and(|s| !s.is_empty()),
                    |url| version_from_tgz(url).is_some(),
                )
            },
            |v| v || delegate,
        );
        let identity = resolved
            .and_then(version_from_tgz)
            .map(|(name, v)| (name, Some(v)))
            .or_else(|| {
                let name = edge_name(&node["edgesIn"]).or_else(|| {
                    if !delegate {
                        return None;
                    }
                    let first = edge_name(&links[0]["edgesIn"])?;
                    links[1..]
                        .iter()
                        .all(|link| edge_name(&link["edgesIn"]).as_ref() == Some(&first))
                        .then_some(first)
                })?;
                Some((name, None))
            });
        let mut sources: Vec<_> = resolved.into_iter().collect();
        if resolved.is_none() && !store && !links.is_empty() {
            sources.extend(links.iter().filter_map(|link| link["resolved"].as_str()));
            sources.extend(node["realpath"].as_str());
            sources.extend(node["path"].as_str());
        }
        Self {
            root,
            sources,
            identity,
            registry,
            bundled: node["inBundle"] == true,
        }
    }

    pub fn trusted_identity(&self) -> Option<(&str, Option<&str>)> {
        self.identity.as_ref().map(|(n, v)| (n.as_str(), *v))
    }

    pub fn trusted_display(&self, node: &Value) -> Value {
        let id = self.trusted_identity();
        serde_json::json!({"name":id.map(|i|i.0).or(node["name"].as_str()),"version":id.and_then(|i|i.1).or(node["version"].as_str())})
    }

    /// Only suggest keys that round-trip and are safe to print in diagnostics.
    pub fn source_key(&self) -> Option<String> {
        if self.registry && self.identity.is_some() {
            return None;
        }
        for source in &self.sources {
            if source.contains('?') || source.chars().any(char::is_control) {
                continue;
            }
            let candidate = if let Some(raw) = source.strip_prefix("git+") {
                let Ok(mut url) = url::Url::parse(raw) else {
                    continue;
                };
                if !matches!(url.scheme(), "ssh" | "https" | "http" | "git")
                    || url.fragment().is_some_and(|s| {
                        !(7..=40).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                {
                    continue;
                }
                url.set_password(None).ok()?;
                url.set_username("").ok()?;
                format!("git+{url}")
            } else if source.starts_with("file:") {
                if source.contains('@') || source.contains('#') {
                    continue;
                }
                source.to_string()
            } else {
                let Ok(url) = url::Url::parse(source) else {
                    continue;
                };
                if !matches!(url.scheme(), "http" | "https")
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.fragment().is_some()
                {
                    continue;
                }
                source.to_string()
            };
            if self.decision(&serde_json::json!({(candidate.clone()):true})) == Some(true) {
                return Some(candidate);
            }
        }
        None
    }

    pub fn decision(&self, policy: &Value) -> Option<bool> {
        if self.bundled {
            return None;
        }
        let mut result = None;
        for (key, value) in policy.as_object()? {
            let Some(allow) = value.as_bool() else {
                continue;
            };
            let Ok(spec) = npa(key, self.root) else {
                continue;
            };
            let matched = match spec.kind {
                Kind::File | Kind::Directory => self.sources.iter().any(|s| {
                    matches_file(s, spec.save_spec.as_deref(), spec.fetch_spec.as_deref())
                }),
                Kind::Remote => self.sources.iter().any(|s| {
                    spec.fetch_spec.as_deref() == Some(*s) || spec.save_spec.as_deref() == Some(*s)
                }),
                Kind::Git => self.sources.first().is_some_and(|s| git_match(key, s)),
                Kind::Range | Kind::Version if self.registry => {
                    let Some((name, version)) = self.trusted_identity() else {
                        continue;
                    };
                    if spec.name.as_deref() != Some(name) {
                        continue;
                    }
                    let range = spec.fetch_spec.as_deref().unwrap_or("");
                    let mut versions = range.split("||").map(str::trim);
                    matches!(range, "*" | "")
                        || (versions.clone().all(|v| SemVer::parse(v).is_ok())
                            && version.map_or(!allow, |v| versions.any(|other| other == v)))
                }
                _ => false,
            };
            if matched {
                if !allow {
                    return Some(false);
                }
                result = Some(true)
            }
        }
        result
    }
}

pub fn is_script_allowed(policy: &Value, resolved: &str, registry: bool) -> Option<bool> {
    PolicySource {
        root: Path::new("."),
        sources: vec![resolved],
        identity: registry
            .then(|| version_from_tgz(resolved))
            .flatten()
            .map(|(name, v)| (name, Some(v))),
        registry,
        bundled: false,
    }
    .decision(policy)
}

pub(crate) fn omitted_decision(policy: &Value, name: &str) -> Option<bool> {
    PolicySource {
        root: Path::new("."),
        sources: vec![],
        identity: Some((name.to_owned(), None)),
        registry: true,
        bundled: false,
    }
    .decision(policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn identity_and_deny_precedence() {
        let url = "https://registry.example/sub/@scope%2fpkg/-/pkg-1.2.3.tgz";
        for (key, expected) in [
            ("@scope/pkg", Some(true)),
            ("@scope/pkg@*", Some(true)),
            ("@scope/pkg@1.2.3", Some(true)),
            ("@scope/pkg@1.2.3 || 2.3.4", Some(true)),
            ("@scope/pkg@latest", None),
            ("@scope/pkg@^1", None),
            ("pkg", None),
        ] {
            assert_eq!(
                is_script_allowed(&json!({key:true}), url, true),
                expected,
                "{key}"
            );
        }
        assert_eq!(
            is_script_allowed(
                &json!({"@scope/pkg":true,"@scope/pkg@1.2.3":false}),
                url,
                true
            ),
            Some(false)
        );
        assert_eq!(
            is_script_allowed(&json!({"@scope/pkg":true}), url, false),
            None
        );
        assert_eq!(
            is_script_allowed(&json!({url:true}), url, false),
            Some(true)
        );
        assert_eq!(
            is_script_allowed(&json!({"file:dep.tgz":true}), "file:dep.tgz", false),
            Some(true)
        );
    }
}
