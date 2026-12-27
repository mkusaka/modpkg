//! Directory dependencies inside an authenticated registry archive.
//! No path supplied by a registry manifest is resolved against the project.
use crate::{Edge, Error, Node, Tree};
use serde_json::{json, Map, Value};
use std::{fs, path::Path};

fn invalid(path: &str) -> Error {
    Error::new("EINVALIDLOCATION", path)
}

fn pinned(pkg: &Value) -> bool {
    pkg["resolved"]
        .as_str()
        .is_some_and(|url| url.starts_with("https://") || url.starts_with("http://"))
        && pkg["integrity"]
            .as_str()
            .is_some_and(|sri| modpkg_ssri::Integrity::parse(sri).is_ok())
        && pkg["link"] != true
        && pkg["inBundle"] != true
}

fn target_path(owner: &str, spec: &str) -> Option<String> {
    let leaf = spec.strip_prefix("file:")?;
    if !super::reify::valid_part(leaf)
        || super::local::is_tarball(spec)
        || super::reify::validate_parents(owner, |key| key == owner).is_err()
    {
        return None;
    }
    Some(format!("{owner}/{leaf}"))
}

// Both halves must be present and the parent must declare the exact link.
// Never use a record alone to look up a directory on disk.
pub(crate) fn record(table: &Map<String, Value>, location: &str) -> bool {
    let entry = &table[location];
    let target = if entry["link"] == true {
        let Some(path) = entry["resolved"].as_str() else {
            return false;
        };
        path
    } else {
        location
    };
    let Some((owner, _)) = target.rsplit_once('/') else {
        return false;
    };
    let Some(parent) = table.get(owner) else {
        return false;
    };
    let Some(deps) = parent["dependencies"].as_object() else {
        return false;
    };
    let Some(fields) = table.get(target).and_then(Value::as_object) else {
        return false;
    };
    if !pinned(parent)
        || fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "name" | "version" | "dev" | "optional" | "devOptional" | "peer"
            )
        })
    {
        return false;
    }
    deps.iter().any(|(name, spec)| {
        let path = spec.as_str().and_then(|s| target_path(owner, s));
        if path.as_deref() != Some(target) {
            return false;
        }
        let top = format!("node_modules/{name}");
        if super::reify::validate_parents(&top, |key| key == top).is_err() {
            return false;
        }
        [top.clone(), format!("{owner}/{top}")].iter().any(|link| {
            (location == target || location == link)
                && table
                    .get(link)
                    .is_some_and(|v| v["link"] == true && v["resolved"] == target)
        })
    })
}

fn inspect(path: &Path, name: &str) -> Result<Value, Error> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path
            .join("package.json")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    {
        return Err(invalid(name));
    }
    let pkg = super::reify::read_manifest(path)?;
    if pkg["name"] != name
        || !pkg["version"]
            .as_str()
            .is_some_and(|v| modpkg_node_semver::valid(v).is_some())
        || [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "scripts",
            "bin",
            "directories",
        ]
        .iter()
        .any(|field| !pkg[field].is_null())
        || !path
            .join("binding.gyp")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(Error::new("EINVALIDPACKAGEDATA", name));
    }
    Ok(pkg)
}

impl Tree {
    fn archive_target(&self, edge: &Edge) -> Option<String> {
        if edge.kind != crate::EdgeType::Prod
            || edge.spec != edge.raw_spec
            || edge.override_key.is_some()
        {
            return None;
        }
        let owner = self.inventory.get(&edge.from)?;
        if owner.target.is_some()
            || !pinned(&owner.package)
            || owner.bundles(&edge.name)
            || self.registry_package_names(owner) != [owner.package_name()]
        {
            return None;
        }
        target_path(&edge.from, &edge.spec)
    }

    pub(crate) fn archive_edge_valid(&self, edge: &Edge, link: &Node) -> bool {
        let Some(target) = &link.target else {
            return false;
        };
        let top = format!("node_modules/{}", edge.name);
        (link.location == top || link.location == format!("{}/{top}", edge.from))
            && self.archive_target(edge).as_ref() == Some(target)
            && self.inventory.get(target).is_some_and(|child| {
                child.target.is_none() && child.edges_out.is_empty() && !child.inert()
            })
    }

    pub(super) fn add_archive_link(
        &mut self,
        edge: &Edge,
        extract: &mut impl FnMut(&Node, &Path) -> Result<(), Error>,
    ) -> Result<bool, Error> {
        let Some(target) = self.archive_target(edge) else {
            return Ok(false);
        };
        let top = format!("node_modules/{}", edge.name);
        super::reify::validate_parents(&top, |key| key == top)?;
        if edge.to.is_some() || self.inventory.get(&target).is_some() {
            return Ok(false);
        }
        let nested = format!("{}/{top}", edge.from);
        let retained = self.original.as_ref().is_some_and(|lock| {
            lock.packages
                .get(&nested)
                .is_some_and(|link| link["link"] == true && link["resolved"] == target)
        });
        let slot = if retained { nested } else { top };
        let mut owner = self.inventory.nodes[&edge.from].clone();
        owner.registry_names = self.registry_package_names(&owner);
        let tmp = tempfile::tempdir().map_err(|e| Error::new("EIO", e.to_string()))?;
        extract(&owner, tmp.path())?;
        let leaf = edge.spec.strip_prefix("file:").unwrap();
        let pkg = inspect(&tmp.path().join(leaf), &edge.name)?;
        let mut body = json!({"name":edge.name});
        if retained {
            body["version"] = pkg["version"].clone();
        }
        let mut child = Node::new(&target, body.clone())?;
        if !retained {
            child.name.clone_from(&edge.name);
        }
        let mut link = Node::new(&slot, body)?;
        link.target = Some(target);
        self.inventory.add(child);
        self.inventory.add(link);
        self.resolve_edges();
        Ok(true)
    }

    pub(super) fn archive_child(&self, node: &Node) -> bool {
        if node.package.get("resolved").is_some() || node.target.is_some() {
            return false;
        }
        let Some((owner, _)) = node.location.rsplit_once('/') else {
            return false;
        };
        self.inventory.get(owner).is_some_and(|parent| {
            parent.edges_out.values().any(|edge| {
                edge.to
                    .as_deref()
                    .and_then(|to| self.inventory.get(to))
                    .is_some_and(|link| {
                        link.target.as_ref() == Some(&node.location)
                            && self.archive_edge_valid(edge, link)
                    })
            })
        })
    }

    pub(super) fn stage_archive_link(&self, stage: &Path, link: &Node) -> Result<(), Error> {
        let target = link.target.as_deref().unwrap();
        let mut path = stage.to_owned();
        for part in target.split('/') {
            path.push(part);
            if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                return Err(invalid(target));
            }
        }
        let pkg = inspect(&path, &link.name)?;
        if link.version.is_some() && link.package["version"] != pkg["version"] {
            return Err(invalid(target));
        }
        let dest = stage.join(&link.location);
        let mut parent = stage.to_owned();
        for part in link.location.rsplit_once('/').unwrap().0.split('/') {
            parent.push(part);
            match parent.symlink_metadata() {
                Ok(m) if m.is_dir() => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&parent).map_err(|_| invalid(&link.location))?;
                }
                _ => return Err(invalid(&link.location)),
            }
        }
        let relative = modpkg_npm_package_arg::relative(&parent, &path);
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink(relative, dest);
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_dir(relative, dest);
        result.map_err(|_| invalid(&link.location))
    }
}
