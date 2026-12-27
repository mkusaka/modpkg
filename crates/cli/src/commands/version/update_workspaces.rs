//! npm/cli lib/utils/update-workspaces.js. The native version command only
//! updates workspace versions and optionally the existing public lock. Review
//! their dependency closure before the first edit, without rebuilding packages.
use crate::commands::workspaces::Scope;
use crate::utils::resolve_allow_scripts;
use modpkg_arborist::{Arborist, ReifyOptions};
use modpkg_config::Config;
use std::path::Path;

/// This Arborist owns the resolved policy only for preflight. Version script
/// execution still gets the original libnpmversion options.
pub(super) struct Review(Arborist);

impl Review {
    pub(super) fn prepare(cfg: &Config, root: &Path) -> Result<Self, String> {
        resolve_allow_scripts::project(cfg, root).map(Self)
    }

    pub(super) fn check(self, scope: &Scope) -> Result<(), String> {
        let mut arb = self.0;
        let tree = arb
            .load_virtual()
            .or_else(|error| {
                if error.code == "ENOLOCK" {
                    arb.load_actual()
                } else {
                    Err(error)
                }
            })
            .map_err(|error| error.to_string())?;
        if let Some(locations) = scope.dependencies(&tree) {
            arb = arb.with_frozen_locations(locations.into_iter().map(str::to_owned).collect());
        }
        let options = ReifyOptions {
            strict_allow_scripts: true,
            ..Default::default()
        };
        tree.preflight_scripts(&arb, options)
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::workspaces::select_at;
    use serde_json::json;
    use std::{collections::BTreeMap, fs};

    fn fixture(name: &str, allowed: bool) -> (tempfile::TempDir, Config, Scope) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let project = json!({
            "name":"project", "workspaces":["packages/*"], "allowScripts":{"native":allowed}
        });
        let owner = json!({"name":name,"version":"1.0.0","dependencies":{"native":"1.0.0"}});
        let lock = json!({
            "lockfileVersion":3,
            "packages":{
                "":project,
                "packages/member":owner,
                (format!("node_modules/{name}")):{"link":true,"resolved":"packages/member"},
                "node_modules/native":{
                    "name":"native","version":"1.0.0","hasInstallScript":true,
                    "resolved":"https://registry.npmjs.org/native/-/native-1.0.0.tgz",
                    "scripts":{"install":"echo unexpected"}
                }
            }
        });
        fs::create_dir_all(root.join("packages/member")).unwrap();
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        fs::write(root.join("packages/member/package.json"), owner.to_string()).unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), root.join("home").display().to_string()),
            ("PREFIX".into(), root.join("prefix").display().to_string()),
        ]);
        let cfg = Config::load_from(root, &env, &BTreeMap::new(), None).unwrap();
        let args = ["-w".to_string(), name.to_string()];
        let selection = select_at(&args, false, root.to_owned(), root).unwrap();
        (tmp, cfg, selection.scope(&args))
    }

    #[test]
    fn reuse_prepared_policy() {
        let (tmp, cfg, scope) = fixture("a", false);
        let root = tmp.path();
        let prepared = Review::prepare(&cfg, root).unwrap();
        assert_eq!(prepared.0.script_policy(), Some(&json!({"native":false})));
        let changed = json!({"name":"project","workspaces":["packages/*"]});
        fs::write(root.join("package.json"), changed.to_string()).unwrap();
        prepared.check(&scope).unwrap();
        let resolved_again = Review::prepare(&cfg, root).unwrap();
        let error = resolved_again.check(&scope).unwrap_err();
        assert!(error.contains("ESTRICTALLOWSCRIPTS"), "{error}");
    }

    #[test]
    fn project_policy_for_strict_review() {
        let (tmp, cfg, scope) = fixture("owner", true);
        let prepared = Review::prepare(&cfg, tmp.path()).unwrap();
        assert_eq!(prepared.0.script_policy(), Some(&json!({"native":true})));
        prepared.check(&scope).unwrap();
        assert!(!tmp.path().join("node_modules").exists());
    }
}
