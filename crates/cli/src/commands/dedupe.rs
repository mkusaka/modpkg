//! Ancestor replacement path of npm/cli dedupe and find-dupes.
pub(super) mod actions;
use super::{ci, install};
use crate::utils::reify_output;
use crate::utils::reify_output::diff::{Details, Package};
use crate::utils::resolve_allow_scripts::project;
use modpkg_arborist::Shrinkwrap;
use std::collections::BTreeMap;
use std::{fs, path::Path};
pub fn dedupe(args: &[String], json: bool, find: bool) -> Result<(), String> {
    let started = std::time::Instant::now();
    if crate::utils::cmd_list::global_requested(args) {
        return Err("EDEDUPEGLOBAL: `mod dedupe` does not work in global mode.".into());
    }
    let mut selection = super::workspaces::select_implicit(args)?;
    if let Some(root) = &selection.workspace_prefix {
        std::env::set_current_dir(root).map_err(|e| e.to_string())?;
    }
    // Config can select a root-only reify after parsing. find-dupes always
    // needs the dry-run option on that path, including after --no-dry-run.
    if find {
        selection.args.push("--dry-run".into());
    }
    if json {
        selection.args.push("--json".into());
    }
    let cfg = ci::config(&selection.args)?;
    let scope = selection.effective_scope(args, &cfg)?;
    if selection.workspace_prefix.is_some() && !scope.filtered() {
        return Err("No workspaces found!".into());
    }
    let scope = scope.filtered().then_some(scope);
    if find && scope.is_some() && cfg.get("dry-run") != Some("true") {
        return Err("EUSAGE: missing find-dupes option value".into());
    }
    let json = json || cfg.get("json") == Some("true");
    let lock_only = cfg.get("package-lock-only") == Some("true");
    let dry = find || cfg.get("dry-run") == Some("true");
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err("EDEDUPEGLOBAL: `mod dedupe` does not work in global mode.".into());
    }
    let arb = project(&cfg, Path::new("."))?;
    let path = Path::new("package-lock.json");
    if path.is_symlink() {
        return Err("Refusing to read a symlinked lockfile".into());
    }
    let has_lock = path.try_exists().map_err(|e| e.to_string())?;
    let mut tree = if has_lock {
        arb.load_virtual().map_err(|e| e.to_string())?
    } else {
        let actual = arb.load_actual().map_err(|e| e.to_string())?;
        for (_, node) in actual.inventory.iter() {
            if let Some(error) = node.errors.first() {
                return Err(error.to_string());
            }
            if node.edges_out.values().any(|edge| !actual.edge_valid(edge)) {
                return Err("ENOLOCK: unresolved dependencies require a package-lock.json".into());
            }
        }
        actual
    };
    let silent = cfg.get("loglevel") == Some("silent");
    let long = cfg.get("long") == Some("true");
    // Normal installs only require the counts. Save the minimal old identity
    // needed to report paths after in-place promotion and removal.
    let before = (scope.is_none() && !silent && (dry || long || json)).then(|| {
        tree.inventory
            .iter()
            .map(|(loc, n)| (loc.to_owned(), (n.name.clone(), n.version.clone())))
            .collect::<BTreeMap<_, _>>()
    });
    let removed = tree.dedupe().map_err(|e| e.to_string())?;
    let (added, hoisted, changed) = tree.hoist_with_changes().map_err(|e| e.to_string())?;
    let removed = removed + hoisted;
    let scoped = scope.is_some();
    // npm reifies the actual installation even if it moved no logical node.
    // A frozen hoisted graph can still differ physically after an earlier
    // omission (or after requesting a new one). Compute the physical diff,
    // including dry-run output; do not save a new public lock just for this.
    let reconcile_existing = !scoped
        && !find
        && !lock_only
        && has_lock
        && removed == 0
        && ci::strategy(&cfg)? == modpkg_arborist::InstallStrategy::Hoisted
        && arb
            .path
            .join("node_modules")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
        && arb
            .path
            .join("node_modules/.store")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let report_reify = (scoped && !lock_only) || reconcile_existing;
    let funding = if !report_reify && !silent && cfg.get("fund") != Some("false") {
        modpkg_libnpmfund::read_tree_with_options(&tree, None, true, None)?["length"]
            .as_u64()
            .unwrap_or(0)
    } else {
        0
    };
    let mut details = Details::new(dry, long, json);
    if let Some(before) = before
        && removed > 0
    {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        for (loc, node) in tree.inventory.iter() {
            let ideal = Package {
                name: &node.name,
                version: node.version.as_deref(),
                path: &cwd.join(loc),
            };
            match before.get(loc) {
                None => details.add(ideal, true),
                Some((name, old)) if *old != node.version => {
                    let actual = Package {
                        name,
                        version: old.as_deref(),
                        path: ideal.path,
                    };
                    details.change(actual, ideal);
                }
                _ => {}
            }
        }
        for (loc, (name, version)) in before {
            if tree.inventory.get(&loc).is_none() {
                details.remove(Package {
                    name: &name,
                    version: version.as_deref(),
                    path: &cwd.join(loc),
                });
            }
        }
    }
    // npm dedupes the full ideal tree and saves its lock, then reconciles
    // unselected actual packages for the physical tree and hidden lock.
    let pending = if !dry && removed > 0 {
        if !has_lock && lock_only {
            return Err("ENOLOCK: dedupe requires a package-lock.json to reify changes".into());
        }
        let lock = tree.lockfile().map_err(|e| e.to_string())?;
        let reference = fs::read(if has_lock {
            path
        } else {
            Path::new("package.json")
        })
        .map_err(|e| e.to_string())?;
        let text = Shrinkwrap::render(&lock, &reference).map_err(|e| e.to_string())?;
        Some(install::stage("package-lock.json", &text)?)
    } else {
        None
    };
    if report_reify {
        ci::reify_selected(
            &cfg,
            Some(tree),
            super::ci::RootScripts::Disabled,
            false,
            "dedupe",
            scope,
            None,
        )
        .map(drop)?;
    } else if pending.is_some() && !lock_only {
        ci::reify_quiet(&cfg, Some(tree), false, true, "dedupe")?;
    }
    if let Some(tmp) = pending {
        tmp.persist("package-lock.json")
            .map_err(|e| e.to_string())?;
    }
    if silent || report_reify {
        return Ok(());
    }
    // package-lock-only skips the physical diff in npm.
    let (added, removed, changed) = if scoped {
        (0, 0, 0)
    } else {
        (added, removed, changed)
    };
    if json {
        println!("{}", details.report(funding));
    } else {
        for line in details.lines() {
            println!("{line}");
        }
        println!(
            "{}",
            reify_output::summary(added, removed, changed, 0, started.elapsed().as_millis())
        );
        if let Some(message) = reify_output::funding(funding, false) {
            println!("{message}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn forwards_script_policy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let pkg = json!({"name":"host","version":"1.0.0","allowScripts":{"canvas":true}});
        std::fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let empty = Default::default();
        let cfg = modpkg_config::Config::load_from(root, &empty, &empty, None).unwrap();
        let arb = project(&cfg, root).unwrap();
        assert_eq!(arb.path, root);
        assert_eq!(arb.script_policy(), Some(&pkg["allowScripts"]));
    }
}
