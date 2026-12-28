//! Installation tree and workspace selection from Arborist.audit in lib/arborist/index.js.
use crate::audit_report::{AuditOptions, AuditReport};
use crate::{Arborist, Edge, Error, Tree};
use serde_json::Value;

impl Arborist {
    fn check_audit_project(&self) -> Result<(), Error> {
        if self.global_install {
            return Err(Error::new(
                "EAUDITGLOBAL",
                "`npm audit` does not support testing globals",
            ));
        }
        Ok(())
    }

    /// Reject global requests before inspecting the project or querying advisories.
    /// Repairs that will be applied also need the installation checks.
    pub fn load_audit_tree(&self, apply_fix: bool) -> Result<Tree, Error> {
        self.check_audit_project()?;
        if apply_fix {
            self.load_virtual_for_install()
        } else {
            self.load_virtual()
        }
    }

    /// packageLock=false uses installed manifests and an in-memory ideal
    /// graph. Neither the public lock nor its hidden cache supplies pins.
    pub fn build_unlocked_audit_tree(
        &self,
        fetch: impl FnMut(&Edge) -> Result<Value, Error>,
    ) -> Result<Tree, Error> {
        self.check_audit_project()?;
        let root = self
            .path
            .canonicalize()
            .map_err(|e| Error::new("EIO", e.to_string()))?;
        let manifest = super::reify::read_manifest(&root)?;
        let actual = self.scan_actual(&root, false, None)?;
        self.build_ideal_tree_at(manifest, Some(&actual), &[], fetch)
    }

    /// Apply Arborist.audit's workspace precedence before constructing a
    /// request. An explicit empty closure must never expand to the full tree.
    pub fn workspace_audit_report<'a>(
        &self,
        tree: &'a Tree,
        options: AuditOptions<'a>,
        names: &[&str],
        enabled: bool,
        warn: impl FnMut(&str, &str),
    ) -> AuditReport<'a> {
        let selected = if !enabled {
            tree.exclude_workspaces_dependency_set()
        } else if names.is_empty() {
            return AuditReport::with_options(Some(tree), options);
        } else {
            tree.workspace_dependency_set(names, self.include_workspace_root, warn)
        };
        AuditReport::with_selection(Some(tree), options, |loc| selected.contains(loc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // workspaces/arborist/test/arborist/audit.js:62
    #[test]
    fn audit_does_not_do_globals() {
        let dir = tempfile::tempdir().unwrap();
        let options = serde_json::json!({"global": true});
        let arb = Arborist::from_options(dir.path(), &options).unwrap();
        let expected = "`npm audit` does not support testing globals";
        for apply_fix in [false, true] {
            let error = arb.load_audit_tree(apply_fix).unwrap_err();
            assert_eq!(error.code, "EAUDITGLOBAL");
            assert_eq!(error.message, expected);
        }
    }
}
