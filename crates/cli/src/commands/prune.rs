//! Prune extraneous packages from the local installation.
use crate::utils::exit_handler::ExitHandler;
use crate::utils::reify_output;
use crate::utils::reify_output::diff::{Details, Package};
use crate::utils::resolve_allow_scripts::project;
use modpkg_package_json::PackageJson;
use std::{collections::HashSet, io::IsTerminal, path::Path};

// npm/cli 7acc3775 build-ideal-tree.js rejects global operations without
// add, rm or update. Never fall back to pruning the invocation directory.
const GLOBAL_ERROR: &str = "global requires add, rm, or update option";

pub fn prune(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let started = std::time::Instant::now();
    // npm ignores positional arguments here. Never let the literal
    // tail override --dry-run or select a different project.
    let args = super::ci::clean_options(args);
    if crate::utils::cmd_list::global_requested(args) {
        super::global::configure_rejection(args, exit)?;
        return Err(GLOBAL_ERROR.into());
    }
    let selection = super::workspaces::select_implicit(args)?;
    let ignored_config = selection.ignored_config();
    selection.enter_install_root()?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let root = selection.workspace_prefix.as_ref().unwrap_or(&cwd);
    let cfg = super::ci::config_at(&selection.args, root)?;
    exit.configure_output(&cfg);
    let json = exit.json;
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err(GLOBAL_ERROR.into());
    }
    super::workspaces::report_ignored_config(&cfg, ignored_config);
    super::script_env::report_legacy(&cfg, &selection.args);
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    let selection = selection
        .configured_targets(args, &cfg)?
        .unwrap_or(selection);
    let root = selection.workspace_prefix.as_ref().unwrap_or(&cwd);
    let enabled = super::workspaces::configured(args, &cfg, selection.workspace_prefix.is_some())?;
    let dry_run = cfg.get("dry-run") == Some("true");
    let pkg = PackageJson::load(root)?;
    for field in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        if let Some(v) = pkg.content.get(field)
            && !v.is_object()
        {
            return Err(format!("EINVALIDPACKAGEDATA: {field}"));
        }
    }
    let arb = pruner(&cfg, root)?;
    let silent = cfg.get("loglevel") == Some("silent");
    let long = cfg.get("long") == Some("true");
    let fund = cfg.get("fund") != Some("false");
    let show = json || dry_run || long;
    let options = super::ci::options(&cfg, false);
    let lock_only = cfg.get("package-lock-only") == Some("true");
    let indent = (cfg.get("format-package-lock") == Some("false")).then_some("");
    let version = super::ci::lockfile_version(&cfg)?;
    let (removed, tree, original) = if lock_only {
        arb.prune_lock_only_with_version(dry_run, indent, version)
            .map(|(tree, original)| (Vec::new(), tree, original))
    } else if selection.workspace_prefix.is_some() {
        // npm passes the selected member names to Arborist. Including the
        // root seeds its dependencies separately, never the root as a member.
        let mut names = Vec::new();
        let mut include_root = false;
        for (name, path) in &selection.targets {
            if path == root {
                include_root = true;
            } else if let Some(name) = name {
                names.push(name.clone());
            }
        }
        if names.is_empty() {
            return Err("No workspaces found!".into());
        }
        arb.prune_selected(options, dry_run, &names, include_root)
            .map(|(removed, tree)| (removed, tree, None))
    } else {
        let use_lock = cfg.get("package-lock") != Some("false");
        arb.prune_with_lock_options(options, dry_run, enabled, use_lock, indent, version)
    }
    .map_err(|e| e.to_string())?;
    if let (Some(from), Some(to)) = (original, version)
        && from != to
        && !matches!(cfg.get("loglevel"), Some("silent" | "error"))
    {
        let message = format!("Converting lock file (package-lock.json) from v{from} -> v{to}");
        super::ci::warn_legacy_lock("shrinkwrap", &message, None);
    }
    if silent {
        return Ok(());
    }
    let mut details = Details::new(dry_run, long, json)
        .with_color(cfg.color_for_tty(std::io::stdout().is_terminal()));
    let mut funding = 0;
    if show {
        for loc in &removed {
            let node = tree.inventory.get(loc);
            let mut path = root.to_path_buf();
            path.extend(loc.split('/'));
            details.remove(Package {
                name: node.map_or_else(
                    || loc.rsplit("node_modules/").next().unwrap_or(loc),
                    |n| n.name.as_str(),
                ),
                version: node.and_then(|n| n.version.as_deref()),
                path: &path,
            });
        }
    }
    if fund {
        let retained: HashSet<_> = tree
            .inventory
            .iter()
            .map(|(loc, _)| loc)
            .filter(|loc| removed.binary_search_by(|r| r.as_str().cmp(loc)).is_err())
            .collect();
        let info = modpkg_libnpmfund::read_tree_with_options(&tree, None, true, Some(&retained))?;
        funding = info["length"].as_u64().unwrap_or(0);
    }
    if json {
        println!("{}", details.report(funding));
    } else {
        for line in details.lines() {
            println!("{line}");
        }
        println!(
            "{}",
            reify_output::summary(0, removed.len(), 0, 0, started.elapsed().as_millis())
        );
        if let Some(message) = reify_output::funding(funding, false) {
            println!("{message}");
        }
    }
    Ok(())
}

fn pruner(cfg: &modpkg_config::Config, root: &Path) -> Result<modpkg_arborist::Arborist, String> {
    let lock =
        cfg.get("package-lock-only") == Some("true") || cfg.get("package-lock") != Some("false");
    Ok(project(cfg, root)?
        .with_omit_registry_resolved(cfg.get("omit-lockfile-registry-resolved") == Some("true"))
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"))
        .with_save(cfg.get("save") != Some("false") && lock))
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
        let arb = pruner(&cfg, root).unwrap();
        assert_eq!(arb.path, root);
        assert_eq!(arb.script_policy(), Some(&pkg["allowScripts"]));
    }
}
