//! Ancestor replacement path of npm/cli dedupe and find-dupes.
use super::{ci, install};
use crate::utils::exit_handler::ExitHandler;
use crate::utils::reify_output;
use crate::utils::reify_output::diff::{Details, Package};
use crate::utils::resolve_allow_scripts::project;
use modpkg_arborist::Shrinkwrap;
use std::collections::BTreeMap;
use std::{fs, io::IsTerminal, path::Path};
pub fn dedupe(args: &[String], exit: &mut ExitHandler, find: bool) -> Result<(), String> {
    let started = std::time::Instant::now();
    // npm ignores positional arguments here. Never let the literal
    // tail override --dry-run or select a different project.
    let args = ci::clean_options(args);
    if crate::utils::cmd_list::global_requested(args) {
        super::global::configure_rejection(args, exit)?;
        return Err("EDEDUPEGLOBAL: `mod dedupe` does not work in global mode.".into());
    }
    let mut selection = super::workspaces::select_implicit(args)?;
    let ignored_config = selection.ignored_config();
    selection.enter_install_root()?;
    // Config can select a root-only reify after parsing. find-dupes always
    // needs the dry-run option on that path, including after --no-dry-run.
    if find {
        // FindDupes.exec dispatches dedupe with an empty argument list.
        // Keep config operands paired, including values resembling package
        // names, and never interpret a literal tail as configuration.
        let mut args = std::mem::take(&mut selection.args).into_iter();
        while let Some(flag) = args.next() {
            if flag == "--" {
                break;
            }
            if flag == "-" || !flag.starts_with('-') {
                continue;
            }
            let takes_value = ci::takes_value(&flag);
            selection.args.push(flag);
            if takes_value {
                let value = args.next().filter(|v| v != "--");
                let value = value.ok_or("EUSAGE: missing find-dupes option value")?;
                selection.args.push(value);
            }
        }
        selection.args.push("--dry-run".into());
    }
    let cfg = ci::config(&selection.args)?;
    exit.configure_output(&cfg);
    let json = exit.json;
    super::workspaces::report_ignored_config(&cfg, ignored_config);
    super::script_env::report_legacy(&cfg, &selection.args);
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    let scope = selection.effective_scope(args, &cfg)?;
    if selection.workspace_prefix.is_some() && !scope.filtered() {
        return Err("No workspaces found!".into());
    }
    let scope = scope.filtered().then_some(scope);
    if find && scope.is_some() && cfg.get("dry-run") != Some("true") {
        return Err("EUSAGE: missing find-dupes option value".into());
    }
    let lock_only = cfg.get("package-lock-only") == Some("true");
    let dry = find || cfg.get("dry-run") == Some("true");
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err("EDEDUPEGLOBAL: `mod dedupe` does not work in global mode.".into());
    }
    let omit = cfg.get("omit-lockfile-registry-resolved") == Some("true");
    let arb = project(&cfg, Path::new("."))?.with_omit_registry_resolved(omit);
    let arb = if lock_only {
        arb.with_install_strategy(ci::strategy(&cfg)?)
    } else {
        arb
    };
    let path = Path::new("package-lock.json");
    if path.is_symlink() {
        return Err("Refusing to read a symlinked lockfile".into());
    }
    // build-ideal-tree.js resets the public baseline when usePackageLock
    // is false. A lock-only request explicitly opts back into that baseline.
    let use_lock = lock_only || cfg.get("package-lock") != Some("false");
    let has_lock = use_lock && path.try_exists().map_err(|e| e.to_string())?;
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
    // npm/cli 7acc3775 reify.js _diffTrees returns before computing
    // any physical additions or removals in packageLockOnly mode.
    let physical = scope.is_none() && !lock_only;
    let before = (physical && !silent && (dry || long || json)).then(|| {
        tree.inventory
            .iter()
            .map(|(loc, n)| (loc.to_owned(), (n.name.clone(), n.version.clone())))
            .collect::<BTreeMap<_, _>>()
    });
    let removed = tree.dedupe().map_err(|e| e.to_string())?;
    let (added, hoisted, changed) = tree.hoist_with_changes().map_err(|e| e.to_string())?;
    let removed = removed + hoisted;
    let scoped = scope.is_some();
    let scoped_payload = scoped && !lock_only;
    let funding = if !scoped_payload && !silent && cfg.get("fund") != Some("false") {
        modpkg_libnpmfund::read_tree_with_options(&tree, None, true, None)?["length"]
            .as_u64()
            .unwrap_or(0)
    } else {
        0
    };
    let mut details = Details::new(dry, long, json)
        .with_color(cfg.color_for_tty(std::io::stdout().is_terminal()));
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
    let mut pending = if !dry && removed > 0 && use_lock {
        if !has_lock && lock_only {
            return Err("ENOLOCK: dedupe requires a package-lock.json to reify changes".into());
        }
        let version = ci::lockfile_version(&cfg)?;
        let lock = tree
            .lockfile_for_install(version, omit)
            .map_err(|e| e.to_string())?;
        let text = if cfg.get("format-package-lock") == Some("false") {
            Shrinkwrap::render_compact(&lock)
        } else {
            let reference = fs::read(if has_lock {
                path
            } else {
                Path::new("package.json")
            })
            .map_err(|e| e.to_string())?;
            Shrinkwrap::render(&lock, &reference)
        }
        .map_err(|e| e.to_string())?;
        Some(install::stage("package-lock.json", &text)?)
    } else {
        None
    };
    if lock_only && !dry && has_lock {
        arb.save_lock_only_with_options(&tree, ci::options(&cfg, false), || {
            if let Some(tmp) = pending.take() {
                tmp.persist(path)
                    .map_err(|e| modpkg_arborist::Error::new("EIO", e.to_string()))?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    } else if scoped_payload {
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
    } else if !dry && removed > 0 && !lock_only {
        ci::reify_quiet(&cfg, Some(tree), false, true, "dedupe")?;
    }
    if let Some(tmp) = pending {
        tmp.persist("package-lock.json")
            .map_err(|e| e.to_string())?;
    }
    if silent || scoped_payload {
        return Ok(());
    }
    // package-lock-only skips the physical diff in npm.
    let (added, removed, changed) = if physical {
        (added, removed, changed)
    } else {
        (0, 0, 0)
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
