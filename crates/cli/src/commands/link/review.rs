//! Script policy for npm link. Review both destinations before mutation.
use crate::utils::resolve_allow_scripts::{Mode, policy};
use modpkg_arborist::{Arborist, install_scripts::get_install_scripts};
use modpkg_config::Config;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) struct Review {
    local: Arborist,
    global: Arborist,
    owners: Vec<PathBuf>,
    strict: bool,
}

impl Review {
    pub(super) fn new(
        cfg: &Config,
        project: &Path,
        base: &Path,
        targets: &[(Option<String>, PathBuf)],
        bare: bool,
        strict: bool,
    ) -> Result<Self, String> {
        let rules = policy(cfg, project, Mode::Project)?;
        let local = Arborist::new(project).with_script_policy(rules.clone());
        let mut global = Arborist::new(base);
        let mut owners = vec![];
        if bare && strict {
            for (_, path) in targets {
                let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
                if !owners.contains(&absolute) {
                    owners.push(absolute);
                }
            }
            for (_, path) in targets {
                let real = path.canonicalize().map_err(|e| e.to_string())?;
                if !owners.contains(&real) {
                    owners.push(real);
                }
            }
        } else if !bare {
            global = global.with_script_policy(rules);
        }
        Ok(Self {
            local,
            global,
            owners,
            strict,
        })
    }

    pub(super) fn check(&self, source: &Path, global: bool) -> Result<(), String> {
        if !self.strict {
            return Ok(());
        }
        let owner = source.canonicalize().map_err(|e| e.to_string())?;
        // Bare registration reviews dependencies under project policy but
        // the project itself is owned by the caller.
        let arb = if global && self.owners.is_empty() {
            &self.global
        } else {
            &self.local
        };
        let rules = arb.script_policy().unwrap_or(&Value::Null);
        let blocked = || "ESTRICTALLOWSCRIPTS: link requires script review".to_string();
        if !self.owners.contains(&owner) {
            let manifest = PackageJson::load(&owner)?.content;
            let scripts = get_install_scripts(&manifest, None, Some(false), false, Some(&owner));
            let key = format!("file:{}", owner.to_string_lossy().replace('\\', "/"));
            if !scripts.is_empty() && rules.get(&key).and_then(Value::as_bool).is_none() {
                return Err(blocked());
            }
        }
        let dependencies = Arborist::new(owner)
            .review_install_scripts()
            .map_err(|e| e.to_string())?;
        if dependencies.iter().any(|dep| dep.decision(rules).is_none()) {
            return Err(blocked());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let manifest = json!({"name":"host","version":"1.0.0","allowScripts":{"canvas":true}});
        fs::write(dir.path().join("package.json"), manifest.to_string()).unwrap();
        dir
    }

    fn review(project: &Path, bare: bool) -> Review {
        Review::new(
            &Config::default(),
            project,
            &project.join("global"),
            &[(None, project.to_owned())],
            bare,
            true,
        )
        .unwrap()
    }

    #[test]
    fn strict_bare_link() {
        let dir = fixture();
        let root = dir.path().canonicalize().unwrap();
        let plan = review(&root, true);
        assert_eq!(plan.local.script_policy(), Some(&json!({"canvas":true})));
        assert!(plan.global.script_policy().is_none());
        assert_eq!(plan.owners, std::slice::from_ref(&root));
        plan.check(&root, true).unwrap();
    }

    #[test]
    fn symlinked_owner() {
        let dir = fixture();
        let parent = tempfile::tempdir().unwrap();
        let alias = parent.path().join("host");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(dir.path(), &alias).unwrap();
        let plan = review(&alias, true);
        let real = dir.path().canonicalize().unwrap();
        assert_eq!(plan.owners, [alias, real]);
    }

    #[test]
    fn local_policy() {
        let dir = fixture();
        let plan = review(dir.path(), false);
        assert_eq!(plan.local.script_policy(), Some(&json!({"canvas":true})));
    }

    #[test]
    fn global_policy() {
        let dir = fixture();
        let plan = review(dir.path(), false);
        assert_eq!(plan.global.script_policy(), Some(&json!({"canvas":true})));
    }
}
