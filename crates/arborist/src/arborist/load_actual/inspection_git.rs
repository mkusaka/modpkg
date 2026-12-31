//! Read-only public lock projection for an ordinary installed GitHub shorthand.
use crate::{Edge, EdgeType, Node, Shrinkwrap, Tree};
use modpkg_hosted_git_info::{from_url, GitHost};
use serde_json::Value;

fn github(raw: &str) -> Option<GitHost> {
    let host = from_url(raw)?;
    (host.provider == "github" && host.auth.is_none()).then_some(host)
}

fn declared_pin(node: &Node, edge: &Edge) -> Option<(GitHost, GitHost)> {
    if !matches!(
        edge.kind,
        EdgeType::Prod | EdgeType::Dev | EdgeType::Optional
    ) || !edge.spec.starts_with("github:")
        || node.is_top()
        || node.target.is_some()
        || !node.errors.is_empty()
        || node.package.get("resolved").is_some()
        || node.package.get("name")?.as_str()?.is_empty()
        || node.package.get("version")?.as_str()?.is_empty()
    {
        return None;
    }
    let request = github(&edge.spec)?;
    if request.committish.is_some() {
        return None;
    }
    let installed_raw = node.package["_resolved"].as_str()?;
    let installed = github(installed_raw)?;
    let pin = installed.committish.as_deref()?;
    if pin.len() != 40 || !pin.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let same_origin = |a: &GitHost| a.user == request.user && a.project == request.project;
    if !same_origin(&installed) || node.package["_from"].as_str() != Some(edge.spec.as_str()) {
        return None;
    }
    Some((request, installed))
}

impl Node {
    /// A raw shorthand is not itself a resolved URL. Do not expose it
    /// as one in ls when there is no public or hidden provenance.
    pub fn uncorroborated_github_shorthand(&self, edge: &Edge) -> bool {
        edge.from.is_empty()
            && edge.to.as_deref() == Some(self.location.as_str())
            && self.location == crate::can_place_dep::child_location("", &edge.name)
            && self.package["_resolved"]
                .as_str()
                .is_some_and(|url| url.starts_with("github:"))
            && declared_pin(self, edge).is_some()
    }
}

fn provenance(node: &Node, edge: &Edge, lock: &Shrinkwrap, raw: &Value) -> Option<String> {
    let (request, installed) = declared_pin(node, edge)?;
    let pin = installed.committish.as_deref()?;
    let same_origin = |a: &GitHost| a.user == request.user && a.project == request.project;
    let compatible_integrity = |row: &Value| {
        node.package["integrity"]
            .as_str()
            .or_else(|| node.package["_integrity"].as_str())
            .zip(row["integrity"].as_str())
            .is_none_or(|(a, b)| a == b)
    };
    let record = if lock.version == 1 {
        let row = raw.get("dependencies")?.get(&edge.name)?;
        if !compatible_integrity(row)
            || row
                .get("resolved")
                .is_some_and(|url| Some(url) != row.get("version"))
            || row
                .get("from")
                .is_some_and(|s| s.as_str() != Some(edge.spec.as_str()))
        {
            return None;
        }
        row.get("version")?.as_str()?
    } else {
        let row = lock.packages.get(&node.location)?;
        if !compatible_integrity(row)
            || row.get("link").is_some_and(|v| v == true)
            || row
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&node.name)
                != node.package["name"].as_str()?
            || row.get("version")?.as_str()? != node.package["version"].as_str()?
        {
            return None;
        }
        row.get("resolved")?.as_str()?
    };
    let locked = github(record)?;
    if !same_origin(&locked) || locked.committish.as_deref() != Some(pin) {
        return None;
    }
    Some(locked.render(
        if locked.representation == "https" {
            "https"
        } else {
            "sshurl"
        },
        false,
        false,
    ))
}

pub(super) fn project(tree: &mut Tree, lock: &Shrinkwrap, fields: &Value) {
    let Some(root) = tree.root() else { return };
    // Root direct children only. No filesystem reads, remote resolution or
    // public-lock-only assumption can synthesize a previously missing node.
    let edits: Vec<_> = root
        .edges_out
        .values()
        .filter_map(|edge| {
            let location = edge.to.as_deref()?;
            if location != crate::can_place_dep::child_location("", &edge.name) {
                return None;
            }
            let node = tree.inventory.get(location)?;
            Some((location.to_owned(), provenance(node, edge, lock, fields)?))
        })
        .collect();
    for (loc, url) in edits {
        if let Some(node) = tree.inventory.nodes.get_mut(&loc) {
            node.manifest_resolution = crate::node::ManifestResolution::Absent;
            node.package["resolved"] = url.into();
        }
    }
}
