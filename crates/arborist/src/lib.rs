//! A partial port of @npmcli/arborist. Locations are graph keys relative to the project.
pub mod add_rm_pkg_deps;
pub mod arborist;
pub mod case_insensitive_map;
pub mod consistent_resolve;
pub mod debug;
mod diff;
pub mod edge;
mod from_path;
pub mod install_scripts;
pub mod inventory;
pub mod link;
pub mod node;
pub mod npm_extension;
pub mod package_extensions;
pub mod printable;
pub mod query_selector_all;
pub mod registry_resolved;
pub mod relpath;
pub mod retire_path;
pub mod script_allowed;
pub mod shrinkwrap;
pub mod signal_handling;
pub mod spec_from_lock;
pub mod timing;
pub mod tracker;
pub mod unreviewed_scripts;
pub mod yarn_lock;

pub use arborist::{Arborist, InstallStrategy, PruneSnapshot, RebuildReport, ReifyOptions, Tree};
pub use diff::{DiffAction, DiffBranch, FilteredDiff};
pub use edge::{Edge, EdgeType};
pub use inventory::Inventory;
pub use link::Link;
pub use node::Node;
pub use shrinkwrap::Shrinkwrap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    /// Offset in UTF-16 code units when a local package manifest could not be parsed.
    pub json_position: Option<usize>,
    /// The public registry lookup found no metadata record, not a missing archive.
    pub(crate) uncached_public_packument: bool,
    /// The configured registry returned HTTP 404 for the verified archive request.
    pub(crate) missing_registry_archive: bool,
    /// Only set when publication failed and rollback itself was incomplete.
    pub rollback: Option<Box<RollbackDetails>>,
}

/// The initiating failure and all unsuccessful recovery operations.
/// Each path identifies an atomic node_modules transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackDetails {
    pub cause: Error,
    pub errors: Vec<RollbackFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackFailure {
    pub path: std::path::PathBuf,
    /// A missing backup indicates removal of a newly installed tree.
    pub backup: Option<std::path::PathBuf>,
    pub cause: Error,
}

impl std::fmt::Display for RollbackFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.backup {
            Some(backup) => write!(
                f,
                "Failed to restore {} from {}",
                self.path.display(),
                backup.display()
            )?,
            None => write!(f, "Failed to remove {}", self.path.display())?,
        }
        write!(f, ": {}", self.cause.message)
    }
}

impl Error {
    /// Mark only a cache-only registry manifest miss with no previous
    /// public response. Keep the usual error for any mandatory consumer.
    pub fn uncached_public_packument(message: impl Into<String>) -> Self {
        Self {
            uncached_public_packument: true,
            ..Self::new("ENOTCACHED", message)
        }
    }

    /// A typed HTTP 404 from an actual request for a pinned registry archive.
    /// Keep the original user-facing fetch error for all mandatory callers.
    pub fn missing_registry_archive(message: impl Into<String>) -> Self {
        Self {
            missing_registry_archive: true,
            ..Self::new("EFETCH", message)
        }
    }

    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            json_position: None,
            uncached_public_packument: false,
            missing_registry_archive: false,
            rollback: None,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        let details = self.rollback.as_ref()?;
        Some(&details.cause)
    }
}

/// An ideal tree failure with npm's optional current provider explanation.
/// The standard error display never includes local paths from the explanation.
#[derive(Debug)]
pub struct IdealTreeError {
    pub error: Error,
    pub current: Option<serde_json::Value>,
}

impl std::fmt::Display for IdealTreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.error, f)
    }
}

impl std::error::Error for IdealTreeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

pub mod calc_dep_flags;
mod gather_dep_set;
mod optional_set;
pub use calc_dep_flags::Flags;
pub mod can_place_dep;
mod dep_valid;
mod peer_entry_sets;
mod place_dep;
pub use can_place_dep::{CanPlaceDep, Placement};
pub mod audit_report;
mod deepest_nesting_target;
pub mod override_set;
mod patch;
pub mod vuln;
pub use patch::apply as apply_patch_to_dir;
pub mod patched_dependencies;
