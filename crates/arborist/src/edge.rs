//! Dependency relationships, corresponding to lib/edge.js.
use crate::node::dependency_metadata;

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
    /// Parse an external request, preserving npm's diagnostic order before
    /// creating an unresolved edge. The empty location is a valid root.
    pub fn from_request(
        source: Option<&crate::Node>,
        kind: &str,
        name: Option<&str>,
        spec: &str,
    ) -> Result<Self, crate::Error> {
        use EdgeType::*;
        let invalid = |message| crate::Error::new("EINVALIDEDGE", message);
        let kind = match kind {
            "prod" => Prod,
            "dev" => Dev,
            "optional" => Optional,
            "peer" => Peer,
            "peerOptional" => PeerOptional,
            "workspace" => {
                Self::validate_workspace_spec(spec)?;
                Workspace
            }
            _ => return Err(crate::Error::new(
                "EINVALIDEDGE",
                format!("invalid type: {kind}\n(valid types are: prod, dev, optional, peer, peerOptional, workspace)"),
            )),
        };
        let name = name.ok_or_else(|| invalid("must provide dependency name"))?;
        let source = source.ok_or_else(|| invalid("must provide \"from\" node"))?;
        Self::from_declaration(source, kind, name, spec)
    }

    pub(crate) fn validate_workspace_spec(spec: &str) -> Result<(), crate::Error> {
        use modpkg_npm_package_arg::{npa, Kind};

        // Parse the full request before interpreting slashes as paths.
        let directory = npa(spec, std::path::Path::new(".")).is_ok_and(|arg| {
            // npm/cli 7acc3775 bundles an older npm-package-arg whose
            // isFileType excludes zstd. A bare lib.tzst remains a name,
            // but an explicit path with that suffix denotes a directory.
            arg.kind == Kind::Directory
                || arg.kind == Kind::File
                    && (arg.raw_spec.starts_with("file:") || arg.raw_spec.contains('/'))
                    && !modpkg_pacote::file::archive_suffix(spec)
        });
        if directory {
            Ok(())
        } else {
            Err(crate::Error::new(
                "EINVALIDEDGE",
                "workspace edges must be a symlink",
            ))
        }
    }

    pub(crate) fn validate_accept(source: &crate::Node, name: &str) -> Result<(), crate::Error> {
        if dependency_metadata(&source.package["acceptDependencies"], name)
            .is_some_and(|value| !value.is_string())
        {
            return Err(crate::Error::new(
                "EINVALIDSPEC",
                "accept field must be a string if provided",
            ));
        }
        Ok(())
    }

    pub(crate) fn from_declaration(
        source: &crate::Node,
        kind: EdgeType,
        name: &str,
        spec: &str,
    ) -> Result<Self, crate::Error> {
        Self::validate_accept(source, name)?;
        Ok(Self {
            name: name.to_owned(),
            spec: crate::arborist::local::archive_request(&source.location, &source.package, spec)
                .unwrap_or_else(|| spec.to_owned()),
            raw_spec: spec.to_owned(),
            override_key: None,
            from: source.location.clone(),
            to: None,
            kind,
        })
    }

    /// The standalone ArboristEdge projection uses effective specs and
    /// omits unavailable locations. A root source is explicitly "".
    pub fn printable(
        &self,
        source: &crate::Node,
        from: Option<&str>,
        error: Option<&str>,
        peer_conflicted: bool,
    ) -> serde_json::Value {
        use serde_json::json;
        let mut out = json!({"name": self.name, "spec": self.spec, "type": self.kind.as_str()});
        if let Some(location) = from {
            out["from"] = location.into();
        }
        if let Some(target) = self.to.as_deref().filter(|value| !value.is_empty()) {
            out["to"] = target.into();
        }
        if let Some(error) = error {
            out["error"] = error.into();
        }
        if peer_conflicted {
            out["peerConflicted"] = true.into();
        }
        if let Some(context) = &source.override_context {
            let rule = context.child(self);
            if !rule.rule().value.is_empty() {
                out["overridden"] = json!(rule.rule().value);
            }
        }
        out
    }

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
        // Node.#loadWorkspaces creates a link edge with no accept option.
        // Only regular declarations inherit a package's fallback ranges.
        if self.workspace() {
            return None;
        }
        let declared = &source.package["acceptDependencies"];
        let ranges = if declared.is_string() {
            source.indexed_accept()?
        } else {
            declared
        };
        let raw = dependency_metadata(ranges, &self.name)?.as_str()?;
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

    /// map-workspaces gives npm a native absolute path. Keep the graph's
    /// portable relative spec and expand only the user-facing request.
    pub fn display_spec(&self, project: &std::path::Path) -> std::borrow::Cow<'_, str> {
        // Only map-workspaces supplied an absolute request. A user
        // override can itself be a relative file: spec, even one that
        // spells the same path as our portable raw spec.
        if self.override_key.is_some() || self.spec != self.raw_spec {
            return self.spec.as_str().into();
        }
        self.display_raw_spec(project)
    }

    pub(crate) fn display_raw_spec(&self, project: &std::path::Path) -> std::borrow::Cow<'_, str> {
        let (true, Some(path)) = (self.workspace(), self.raw_spec.strip_prefix("file:")) else {
            return self.raw_spec.as_str().into();
        };
        #[cfg(windows)]
        let path = path.replace('/', "\\");
        format!("file:{}", project.join(path).display()).into()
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
    /// Inspect a request captured before a graph edit. Match the declaration
    /// by owner, name, kind and raw spec, but resolve its target and overrides
    /// from the live inventory. Replaced requests lose both endpoints.
    pub fn edge_state(&self, request: &Edge, peer_conflicted: bool) -> serde_json::Value {
        let current = self
            .inventory
            .get(&request.from)
            .and_then(|owner| owner.edges_out.get(&request.name))
            .filter(|edge| edge.kind == request.kind && edge.raw_spec == request.raw_spec);
        let edge = current.unwrap_or(request);
        let error = match current {
            Some(edge) => self.edge_error(edge),
            None => Some("DETACHED"),
        };
        serde_json::json!({
            "dev":edge.dev(),
            "error":error,
            "from":current.map(|e| &e.from),
            "invalid":error == Some("INVALID"),
            "missing":error == Some("MISSING"),
            "name":edge.name,
            "optional":edge.optional(),
            "peer":edge.peer(),
            "peerConflicted":peer_conflicted,
            "peerLocal":error == Some("PEER LOCAL"),
            "spec":edge.spec,
            "to":current.and_then(|e| e.to.as_ref()),
            "type":edge.kind.as_str(),
            "valid":error.is_none(),
            "workspace":edge.workspace()
        })
    }

    pub(crate) fn peer_local(
        &self,
        edge: &Edge,
        source: &crate::Node,
        target: &crate::Node,
    ) -> bool {
        edge.peer()
            && !self.is_top_for_peers(source)
            && target.in_node_modules() == Some(source.location.as_str())
    }

    pub fn edge_error(&self, edge: &Edge) -> Option<&'static str> {
        let Some(source) = self.inventory.get(&edge.from) else {
            return Some("DETACHED");
        };
        let Some(target) = edge.to.as_deref().and_then(|loc| self.inventory.get(loc)) else {
            return (!edge.optional()).then_some("MISSING");
        };
        if self.peer_local(edge, source, target) {
            return Some("PEER LOCAL");
        }
        (!self.edge_valid(edge)).then_some("INVALID")
    }
}
