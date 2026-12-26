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
