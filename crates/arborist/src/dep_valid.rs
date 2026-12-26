//! Registry, alias, and remote cases from lib/dep-valid.js.
use crate::{Edge, Node, Tree};
use modpkg_node_semver::{Options, Range, SemVer};

impl Node {
    pub fn dep_valid(&self, requested: &str) -> bool {
        let spec = requested.trim();
        if spec.is_empty() || spec == "*" {
            return true;
        }
        let resolved = self.package["resolved"].as_str();
        if spec.starts_with("https://") || spec.starts_with("http://") {
            return resolved == Some(spec);
        }
        if let Some(alias) = spec.strip_prefix("npm:") {
            let inner = alias
                .rsplit_once('@')
                .filter(|(name, _)| !name.is_empty())
                .map_or("*", |(_, spec)| spec);
            return !inner.starts_with("npm:") && self.dep_valid(inner);
        }
        let opts = Options {
            loose: true,
            ..Options::default()
        };
        if let Ok(range) = Range::parse_with(spec, opts) {
            return self
                .version
                .as_deref()
                .and_then(|v| SemVer::parse_with(v, opts).ok())
                .is_some_and(|v| range.test(&v));
        }
        // Registry tags do not appear in the resolved tarball URL.
        spec.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && resolved.is_some_and(|r| r.starts_with("https://") || r.starts_with("http://"))
    }
}

impl Tree {
    pub fn edge_valid(&self, edge: &Edge) -> bool {
        let Some(target) = edge.to.as_deref().and_then(|to| self.inventory.get(to)) else {
            return edge.optional();
        };
        let Some(source) = self.inventory.get(&edge.from) else {
            return false;
        };
        if edge.peer()
            && !source.is_top()
            && target.location == format!("{}/node_modules/{}", source.location, edge.name)
        {
            return false;
        }
        target.dep_valid(&edge.spec)
            || source.package["acceptDependencies"][&edge.name]
                .as_str()
                .is_some_and(|alt| target.dep_valid(alt))
    }
}
