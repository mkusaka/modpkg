//! Link inspection for npm's buildIdealTree follow option. Never access
//! installed module directories or stage files in an external project.
use super::{Arborist, Edge, Error, IdealPreview, Node, Tree};
use crate::arborist::local;
use serde_json::Value;

fn module(spec: &str) -> Option<&str> {
    let raw = spec.strip_prefix("file:")?;
    let target = raw.strip_prefix("./").unwrap_or(raw);
    target.starts_with("node_modules/").then_some(target)
}

impl Arborist {
    // A link can sort before or after its target. Resolve ordinary root
    // providers before attaching these consumers to their graph nodes.
    pub(in crate::arborist::build_ideal_tree) fn defer_preview_links(
        &self,
        root: &mut Value,
    ) -> Result<Vec<Edge>, Error> {
        if self.install_links
            || self.linked
            || !root["workspaces"].is_null()
            || !root["overrides"].is_null()
        {
            return Ok(Vec::new());
        }
        let external = |spec: &str| {
            self.directories
                .as_ref()
                .is_some_and(|dirs| dirs.sibling(spec).is_some())
        };
        if !root["dependencies"].as_object().is_some_and(|deps| {
            deps.values()
                .filter_map(Value::as_str)
                .any(|spec| module(spec).is_some() || external(spec))
        }) {
            return Ok(Vec::new());
        }
        let owner = Node::new("", root.clone())?;
        let mut deferred = Vec::new();
        for edge in owner.edges_out.values().filter(|edge| edge.prod()) {
            if module(&edge.spec).is_none() && !external(&edge.spec) {
                continue;
            }
            if self.directory_blocked(edge, &owner) {
                return Err(self.directory_error());
            }
            root["dependencies"]
                .as_object_mut()
                .expect("dependency map")
                .shift_remove(&edge.name);
            deferred.push(edge.clone());
        }
        Ok(deferred)
    }

    pub(in crate::arborist::build_ideal_tree) fn attach_preview_links(
        &self,
        preview: &mut IdealPreview,
        links: Vec<Edge>,
        lock: Option<&Tree>,
    ) -> Result<(), Error> {
        for edge in links {
            let target = if let Some(location) = module(&edge.spec) {
                let provider = preview
                    .inventory
                    .get(location)
                    .filter(|node| {
                        node.target.is_none()
                            && node.in_node_modules() == Some("")
                            && node.edges_in.iter().any(|(from, _)| from.is_empty())
                    })
                    .ok_or_else(|| Error::new("ERESOLVE", location))?;
                provider.location.clone()
            } else {
                let (location, mut package) = self.local_package(&edge.spec)?;
                let locked = lock
                    .and_then(|tree| tree.inventory.get(&location))
                    .filter(|node| {
                        node.target.is_none() && node.package["name"] == package["name"]
                    });
                if let Some(previous) = locked {
                    package.clone_from(&previous.package);
                }
                if preview.inventory.get(&location).is_none() {
                    let mut target = Node::new(&location, package)?;
                    if locked.is_none() {
                        target.name = target.package_name().to_owned();
                    }
                    preview.0.inventory.add(target);
                    if self.directories.as_ref().is_some_and(|dirs| dirs.follow) {
                        self.follow_external(preview, &location)?;
                    }
                }
                location
            };
            preview.0.inventory.nodes[""].package["dependencies"][&edge.name] =
                edge.raw_spec.clone().into();
            attach(preview, "", edge, &target)?;
        }
        Ok(())
    }

    fn follow_external(&self, preview: &mut IdealPreview, base: &str) -> Result<(), Error> {
        let mut pending = vec![String::new()];
        while let Some(relative) = pending.pop() {
            let owner = if relative.is_empty() {
                base.to_owned()
            } else {
                format!("{base}/{relative}")
            };
            let requests: Vec<_> = preview.inventory.nodes[&owner]
                .edges_out
                .values()
                .filter(|edge| edge.prod() && !local::is_tarball(&edge.spec))
                .cloned()
                .collect();
            for edge in requests {
                let Some(child) = local::directory_request(&relative, &edge.spec) else {
                    continue;
                };
                let target = format!("{base}/{child}");
                if preview.inventory.get(&target).is_none() {
                    if self.directory_blocked(&edge, &preview.inventory.nodes[""]) {
                        return Err(self.directory_error());
                    }
                    let (_, package) = self.local_package(&target)?;
                    preview.0.inventory.add(Node::new(&target, package)?);
                    pending.push(child);
                }
                attach(preview, base, edge, &target)?;
            }
        }
        Ok(())
    }
}

fn attach(
    preview: &mut IdealPreview,
    base: &str,
    mut edge: Edge,
    target: &str,
) -> Result<(), Error> {
    let slot = format!("node_modules/{}", edge.name);
    crate::arborist::reify::validate_parents(&slot, |loc| loc == slot)?;
    let location = if base.is_empty() {
        slot
    } else {
        format!("{base}/{slot}")
    };
    let inventory = &mut preview.0.inventory;
    if let Some(existing) = inventory.get(&location) {
        if existing.target.as_deref() != Some(target) {
            return Err(Error::new("ERESOLVE", location));
        }
    } else {
        let mut link = Node::new(&location, inventory.nodes[target].package.clone())?;
        link.target = Some(target.to_owned());
        link.edges_out.clear();
        inventory.add(link);
    }
    let from = edge.from.clone();
    let name = edge.name.clone();
    edge.to = Some(location.clone());
    inventory.nodes[&from].edges_out.insert(name.clone(), edge);
    inventory.nodes[&location].edges_in.push((from, name));
    Ok(())
}

impl IdealPreview {
    pub(super) fn directory_link_matches(&self, edge: &Edge) -> bool {
        if !edge.prod() || edge.spec != edge.raw_spec {
            return false;
        }
        let Some(link) = edge.to.as_ref().and_then(|loc| self.inventory.get(loc)) else {
            return false;
        };
        let Some(target) = link.target.as_deref().filter(|_| link.name == edge.name) else {
            return false;
        };
        if edge.from.is_empty() {
            return module(&edge.spec) == Some(target)
                && self.inventory.get(target).is_some_and(|node| {
                    node.target.is_none() && node.in_node_modules() == Some("")
                });
        }
        let Some(base) = link.in_node_modules().filter(|loc| loc.starts_with("../")) else {
            return false;
        };
        let from = if edge.from == base {
            ""
        } else if let Some(child) = edge
            .from
            .strip_prefix(base)
            .and_then(|s| s.strip_prefix('/'))
        {
            child
        } else {
            return false;
        };
        local::directory_request(from, &edge.spec)
            .is_some_and(|child| target == format!("{base}/{child}"))
    }
}
