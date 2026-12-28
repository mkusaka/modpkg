//! Lockfile-backed tree selection from Arborist.audit in lib/arborist/index.js.
use crate::{Arborist, Error, Tree};

impl Arborist {
    /// Reject global requests before inspecting the project or querying advisories.
    /// Repairs that will be applied also need the installation checks.
    pub fn load_audit_tree(&self, apply_fix: bool) -> Result<Tree, Error> {
        if self.global_install {
            return Err(Error::new(
                "EAUDITGLOBAL",
                "`npm audit` does not support testing globals",
            ));
        }
        if apply_fix {
            self.load_virtual_for_install()
        } else {
            self.load_virtual()
        }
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
