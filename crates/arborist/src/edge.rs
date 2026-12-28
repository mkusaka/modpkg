//! Dependency relationships, corresponding to lib/edge.js.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum EdgeType {
    Prod,
    Dev,
    Optional,
    Peer,
    PeerOptional,
    Workspace,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Edge {
    pub from: String,
    pub to: Option<String>,
    pub name: String,
    pub spec: String,
    pub raw_spec: String,
    pub override_key: Option<String>,
    pub kind: EdgeType,
}

impl Edge {
    pub(crate) fn reset_override(&mut self, package: &serde_json::Value) {
        // The effective file request remains relative to its containing archive
        // even when discarding overrides from an earlier ideal tree.
        if let Some(request) =
            crate::arborist::local::archive_request(&self.from, package, &self.raw_spec)
        {
            self.spec = request;
        } else {
            self.spec.clone_from(&self.raw_spec);
        }
        self.override_key = None;
    }

    pub fn optional(&self) -> bool {
        matches!(self.kind, EdgeType::Optional | EdgeType::PeerOptional)
    }

    pub fn peer(&self) -> bool {
        matches!(self.kind, EdgeType::Peer | EdgeType::PeerOptional)
    }

    /// Like npm's Edge.accept, an explicitly empty alternate range means
    /// any version, while an absent range permits no fallback.
    pub fn accept<'a>(&self, source: &'a crate::Node) -> Option<&'a str> {
        let raw = source.package["acceptDependencies"][&self.name].as_str()?;
        Some(if raw.is_empty() { "*" } else { raw })
    }

    pub fn missing(&self) -> bool {
        self.to.is_none() && !self.optional()
    }
}

impl EdgeType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prod => "prod",
            Self::Dev => "dev",
            Self::Optional => "optional",
            Self::Peer => "peer",
            Self::PeerOptional => "peerOptional",
            Self::Workspace => "workspace",
        }
    }
}

impl Edge {
    pub fn workspace(&self) -> bool {
        self.kind == EdgeType::Workspace
    }
    pub fn prod(&self) -> bool {
        self.kind == EdgeType::Prod
    }
    pub fn dev(&self) -> bool {
        self.kind == EdgeType::Dev
    }

    /// The caller controls recursion through the source explanation. This
    /// keeps cyclic graph walks bounded by the original node traversal.
    pub fn explain(
        &self,
        from: Option<serde_json::Value>,
        bundled: bool,
        error: Option<&str>,
    ) -> serde_json::Value {
        use serde_json::json;
        let mut why = json!({"type":self.kind.as_str(),"name":self.name,"spec":self.spec});
        if self.raw_spec != self.spec {
            why["rawSpec"] = json!(self.raw_spec);
            why["overridden"] = true.into();
        }
        if bundled {
            why["bundled"] = true.into();
        }
        if let Some(error) = error {
            why["error"] = error.into();
        }
        if let Some(source) = from {
            why["from"] = source;
        }
        why
    }
}

impl crate::Tree {
    pub fn edge_error(&self, edge: &Edge) -> Option<&'static str> {
        let Some(source) = self.inventory.get(&edge.from) else {
            return Some("DETACHED");
        };
        let Some(target) = edge.to.as_deref().and_then(|loc| self.inventory.get(loc)) else {
            return (!edge.optional()).then_some("MISSING");
        };
        if edge.peer()
            && !source.is_top()
            && target.location == format!("{}/node_modules/{}", source.location, edge.name)
        {
            return Some("PEER LOCAL");
        }
        (!self.edge_valid(edge)).then_some("INVALID")
    }
}
