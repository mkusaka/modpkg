//! Package nodes and dependency loading, corresponding to lib/node.js.
use crate::{Edge, EdgeType, Error};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub location: String,
    pub version: Option<String>,
    pub package: Value,
    pub target: Option<String>,
    pub edges_out: BTreeMap<String, Edge>,
    pub edges_in: Vec<(String, String)>,
}

impl Node {
    pub fn new(location: &str, mut package: Value) -> Result<Self, Error> {
        if !package.is_object() {
            return Err(Error::new("EINVALIDPACKAGEDATA", location));
        }
        let (parent, leaf) = location.rsplit_once('/').unwrap_or(("", location));
        let scope = parent.rsplit('/').next().unwrap_or_default();
        let name = if location.is_empty() {
            package["name"].as_str().unwrap_or_default().to_owned()
        } else if scope.starts_with('@') {
            format!("{scope}/{leaf}")
        } else {
            leaf.to_owned()
        };
        if package["name"].is_null() {
            package["name"] = name.clone().into();
        }
        let mut node = Self {
            name,
            version: package["version"].as_str().map(str::to_owned),
            location: location.into(),
            package,
            target: None,
            edges_out: BTreeMap::new(),
            edges_in: Vec::new(),
        };
        node.load_deps()?;
        Ok(node)
    }

    pub fn is_top(&self) -> bool {
        !self.location.split('/').any(|part| part == "node_modules")
    }

    pub fn package_name(&self) -> &str {
        self.package["name"].as_str().unwrap_or(&self.name)
    }

    fn load_deps(&mut self) -> Result<(), Error> {
        use EdgeType::*;
        // A later dependency declaration replaces the earlier edge.
        for (field, kind) in [
            ("peerDependencies", Peer),
            ("dependencies", Prod),
            ("optionalDependencies", Optional),
            ("devDependencies", Dev),
        ] {
            if kind == Dev && !self.is_top() {
                continue;
            }
            let Some(deps) = self.package[field].as_object() else {
                continue;
            };
            for (name, spec) in deps {
                let kind = if kind == Peer
                    && self.package["peerDependenciesMeta"][name]["optional"] == true
                {
                    PeerOptional
                } else {
                    kind
                };
                let spec = spec
                    .as_str()
                    .ok_or_else(|| Error::new("EINVALIDSPEC", format!("invalid {field}.{name}")))?;
                self.edges_out.insert(
                    name.clone(),
                    Edge {
                        name: name.clone(),
                        spec: spec.to_owned(),
                        from: self.location.clone(),
                        to: None,
                        kind,
                    },
                );
            }
        }
        Ok(())
    }
}
