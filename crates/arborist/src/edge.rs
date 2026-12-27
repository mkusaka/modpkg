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

    pub fn missing(&self) -> bool {
        self.to.is_none() && !self.optional()
    }
}
