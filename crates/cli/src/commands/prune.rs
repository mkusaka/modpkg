//! Prune extraneous packages from the local installation.
mod omission;
use crate::utils::reify_output;
use crate::utils::reify_output::diff::{Details, Package};
use crate::utils::resolve_allow_scripts::project;
use modpkg_package_json::PackageJson;
use std::{collections::HashSet, path::Path};
pub fn prune(args: &[String], json: bool) -> Result<(), String> {
    let started = std::time::Instant::now();
    let selection = super::workspaces::select_implicit(args)?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let root = selection.workspace_prefix.as_ref().unwrap_or(&cwd);
    let cfg = super::ci::config_at(&selection.args, root)?;
    let selection = selection
        .configured_targets(args, &cfg)?
        .unwrap_or(selection);
    let root = selection.workspace_prefix.as_ref().unwrap_or(&cwd);
    let enabled = super::workspaces::configured(args, &cfg, selection.workspace_prefix.is_some())?;
    let dry_run = cfg.get("dry-run") == Some("true");
    let lock_only = cfg.get("package-lock-only") == Some("true");
    let plan_only = dry_run || lock_only;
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
    let json = json || cfg.get("json") == Some("true");
    let silent = cfg.get("loglevel") == Some("silent");
    let long = cfg.get("long") == Some("true");
    let fund = cfg.get("fund") != Some("false");
    let show = json || dry_run || long;
    let options = super::ci::options(&cfg, false);
    let hoisted_local_project = enabled
        && cfg.get("global") != Some("true")
        && selection.workspace_prefix.is_none()
        && super::ci::strategy(&cfg)? == modpkg_arborist::InstallStrategy::Hoisted
        && cfg.get("package-lock-only") != Some("true");
    // Preserve the existing restore and report gates; only the explicitly
    // unsaved fresh hidden projection may enter with package-lock disabled.
    let hoisted_project = hoisted_local_project && cfg.get("package-lock") != Some("false");
    if hoisted_project
        && options.ignore_scripts
        && let Some(ideal) = omission::restorable(&arb, options, |names, url| {
            super::ci::registry_tarball(&cfg, names, url)
        })
    {
        // npm prune rebuilds an ideal tree before reify. This narrow path can
        // restore packages excluded by an earlier --omit without touching the
        // public lock or authorizing an unseen package or lifecycle script.
        return super::ci::reify_selected(
            &cfg,
            Some(ideal),
            super::ci::RootScripts::Disabled,
            false,
            "prune",
            None,
            None,
        )
        .map(drop);
    }
    let (mut removed, tree, mut filtered) = if selection.workspace_prefix.is_some() {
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
        arb.prune_selected(options, plan_only, &names, include_root)
            .map(|(removed, tree)| (removed, tree, None))
    } else {
        let fresh_partial = options.ignore_scripts
            && !plan_only
            && (options.omit.dev ^ options.omit.optional)
            && !options.omit.peer;
        let snapshot = if hoisted_project && fresh_partial && cfg.get("save") != Some("false") {
            arb.prune_with_fresh_hidden_report_snapshot(options, plan_only, enabled)
        } else if hoisted_local_project
            && fresh_partial
            && (cfg.get("save") == Some("false") || cfg.get("package-lock") == Some("false"))
        {
            arb.prune_with_fresh_headerless_report_snapshot(options, plan_only, enabled)
        } else {
            arb.prune_with_report_snapshot(options, plan_only, enabled)
        };
        snapshot.map(|snapshot| (snapshot.removed, snapshot.tree, snapshot.filtered_removals))
    }
    .map_err(|e| e.to_string())?;
    if lock_only {
        // No physical retirement or bin cleanup may run in lock-only mode,
        // even for a filtered workspace, no-save, or an unsupported lock.
        if !dry_run {
            arb.save_prune_metadata_only(&tree)
                .map_err(|e| e.to_string())?;
        }
        removed.clear();
        filtered = None;
    }
    // In the disabled-workspaces route, npm reports the filtered reify diff
    // and counts funding from its resulting logical tree, including nodes
    // outside the filter. The separate cleanup remains a physical removal.
    let reported = filtered.as_deref().unwrap_or(&removed);
    if silent {
        return Ok(());
    }
    let mut details = Details::new(dry_run, long, json);
    let mut funding = 0;
    if show {
        for loc in reported {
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
            .filter(|loc| reported.binary_search_by(|r| r.as_str().cmp(loc)).is_err())
            .collect();
        let info = modpkg_libnpmfund::read_tree_with_options(&tree, None, true, Some(&retained))?;
        funding = info["length"].as_u64().unwrap_or(0);
    }
    if json {
        let mut report = details.report(funding);
        if hoisted_project
            && options.omit != modpkg_arborist::Flags::default()
            && removed.iter().any(|loc| loc.contains("/node_modules/"))
        {
            let flags = tree.calc_dep_flags(modpkg_arborist::Flags::default());
            if removed.iter().all(|loc| {
                flags
                    .get(loc.as_str())
                    .is_some_and(|f| !f.extraneous && f.should_omit(options.omit))
            }) {
                super::dedupe::actions::order(&mut report, root, &tree, &tree);
            }
        }
        println!(
            "{}",
            modpkg_cli::display::pretty_json(&report).map_err(|e| e.to_string())?
        );
    } else {
        for line in details.lines() {
            println!("{line}");
        }
        println!(
            "{}",
            reify_output::summary(0, reported.len(), 0, 0, started.elapsed().as_millis())
        );
        if let Some(message) = reify_output::funding(funding, false) {
            println!("{message}");
        }
    }
    Ok(())
}

fn pruner(cfg: &modpkg_config::Config, root: &Path) -> Result<modpkg_arborist::Arborist, String> {
    Ok(project(cfg, root)?
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"))
        .with_save(
            cfg.get("save") != Some("false")
                && (cfg.get("package-lock-only") == Some("true")
                    || cfg.get("package-lock") != Some("false")),
        ))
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
