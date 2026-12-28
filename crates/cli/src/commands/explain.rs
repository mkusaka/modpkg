//! npm/cli lib/commands/explain.js and the node and edge explain methods.
use modpkg_arborist::{Arborist, Flags, Node, node::explain::Explainer};
use modpkg_cli::error_report::explain_eresolve::explain_node;
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::json;
use std::{collections::HashSet, io::IsTerminal, path::Path};

fn matches_spec(node: &Node, spec: &str) -> bool {
    // Valid bare names and filesystem locations have already been handled.
    // The remaining selector must parse as a version or range.
    npa(spec, Path::new(".")).is_ok_and(|s| {
        matches!(s.kind, Kind::Version | Kind::Range)
            && s.name.is_some()
            && s.name.as_deref() == node.declared_name()
            && node.dep_valid(&s.raw_spec)
    })
}

fn explain_location(
    tree: &modpkg_arborist::Tree,
    root: &Path,
    cwd: &Path,
    arg: &str,
) -> Option<String> {
    let normalized = arg.replace('\\', "/");
    let direct = normalized.trim_end_matches('/');
    if !direct.is_empty() && tree.inventory.get(direct).is_some() {
        return Some(direct.to_owned());
    }
    let absolute = super::workspaces::resolved_filter(cwd, &normalized);
    let location = if let Ok(relative) = absolute.strip_prefix(root) {
        relative.to_string_lossy().replace('\\', "/")
    } else if Path::new(arg).is_absolute() {
        // An absolute path can still name this project through macOS
        // /var or the Windows verbatim prefix. Canonicalize both sides.
        let canonical = absolute.canonicalize().ok()?;
        let base = root.canonicalize().ok()?;
        canonical
            .strip_prefix(base)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/")
    } else {
        return None;
    };
    tree.inventory.get(&location).map(|_| location)
}

pub fn explain(
    input: &[String],
    exit: &mut crate::utils::exit_handler::ExitHandler,
) -> Result<(), String> {
    let selection = super::workspaces::select_inspection(input)?;
    let mut args = Vec::new();
    let mut prefix = None;
    let mut cli = std::collections::BTreeMap::new();
    let mut options = super::ls::InspectionOptions::default();
    let mut iter = selection.args.iter().peekable();
    while let Some(arg) = iter.next() {
        if super::ls::inspection_option(arg, &mut iter, &mut cli)
            || options.dependency(arg, &mut iter, &mut cli, |arg| args.push(arg))?
            || super::ls::listing_option(arg, &mut iter, &mut cli, |arg| args.push(arg))?
        {
            continue;
        }
        match arg.as_str() {
            "--global" | "-g" => {
                cli.insert("global".into(), "true".into());
                continue;
            }
            "--prefix" => {
                prefix = Some(iter.next().ok_or("EUSAGE: missing prefix")?.as_str());
                continue;
            }
            s if s.starts_with("--prefix=") => {
                prefix = Some(&s[9..]);
                continue;
            }
            "--" => {
                args.extend(iter.map(String::as_str));
                break;
            }
            _ => {}
        }
        if arg.starts_with('-') {
            return Err("EUSAGE: explain <package-spec> ...".into());
        } else {
            args.push(arg.as_str());
        }
    }
    let local = selection
        .workspace_prefix
        .clone()
        .unwrap_or_else(|| selection.targets[0].1.clone());
    let config = modpkg_config::Config::load_with_cli(&local, &cli).map_err(|e| e.to_string())?;
    let json = config
        .get("json")
        .map_or(exit.json, |value| value == "true");
    exit.json = json;
    exit.silent = config.get("loglevel") == Some("silent");
    selection.warn_inspection_config(&config);
    options.report(&config, input)?;
    let scope = selection.inspection_scope(input, &config)?;
    if args.is_empty() {
        return Err(super::help::usage_error("explain", ""));
    }
    let global = config.get("global") == Some("true") || config.get("location") == Some("global");
    // npm explain passes npm.prefix directly to Arborist, even on Unix
    // where query instead resolves the parent of npm.dir.
    let root = if global {
        if selection.workspace_prefix.is_some() {
            return Err("EUSAGE: Workspaces not supported for global packages".into());
        }
        super::prefix::inspection_prefix(&config, prefix)?
    } else {
        local
    };
    let arborist = Arborist::new(&root);
    let global_tree = global || config.flat_global();
    let mut tree = if global_tree {
        super::prefix::inspection_tree(&arborist)
    } else {
        arborist.load_actual()
    }
    .map_err(|e| e.to_string())?;
    // Arborist's packageName index covers the loaded inventory. Synthetic
    // workspace links are appended after indexing and participate only
    // in location lookups and full inventory scans for version ranges.
    let indexed_len = tree.inventory.iter().len();
    if !global_tree && config.get("install-strategy") == Some("linked") {
        tree.synthesize_workspace_links()
            .map_err(|e| e.to_string())?;
    }
    let allowed = scope.explain_dependencies(&tree);
    let flags = tree.calc_dep_flags(Flags::default());
    let bundled = tree.bundled_locations();
    let mut results = Vec::new();
    let mut selected = HashSet::new();
    // Dependents report the physical global root, even when the requested
    // prefix crosses a symlink. Keep the lexical root for argument selection.
    let origin = if cfg!(unix) && global {
        root.canonicalize().map_err(|e| e.to_string())?
    } else {
        root.clone()
    };
    let explain = Explainer::new(&tree, &origin).with_actual_order(indexed_len);
    let current = std::env::current_dir().map_err(|e| e.to_string())?;
    let cwd = crate::utils::cmd_list::invocation_directory().unwrap_or(&current);
    for &arg in &args {
        // Explain.getNodes tries a valid package name first, then the
        // inventory key, then a path resolved against the original cwd.
        // Stay lexical here so that a symlink selects the link itself.
        let by_name = modpkg_validate_npm_package_name::validate(arg).valid_for_old_packages;
        let loc = if by_name {
            None
        } else {
            explain_location(&tree, &root, cwd, arg)
        };
        let nodes = tree.inventory.iter();
        let limit = if by_name { indexed_len } else { nodes.len() };
        for (location, node) in nodes.take(limit) {
            if allowed.as_ref().is_some_and(|set| !set.contains(location)) {
                continue;
            }
            let matched = if by_name {
                node.declared_name() == Some(arg)
            } else if let Some(loc) = &loc {
                location == loc.as_str()
            } else {
                matches_spec(node, arg)
            };
            if !matched || !selected.insert(location) {
                continue;
            }
            let mut result = explain.command_node(location)?;
            let f = flags[location];
            if f.extraneous {
                result["extraneous"] = json!(true);
            } else {
                result["dev"] = json!(f.dev);
                result["optional"] = json!(f.optional);
                result["devOptional"] = json!(f.dev_optional);
                result["peer"] = json!(f.peer);
                result["bundled"] = json!(bundled.contains(location));
                result["overridden"] = json!(tree.overridden(node));
            }
            results.push(result);
        }
    }
    if results.is_empty() {
        return Err(format!(
            "No dependencies found matching {}",
            args.join(", ")
        ));
    }
    if json {
        println!(
            "{}",
            modpkg_cli::display::pretty_json(&results).map_err(|e| e.to_string())?
        );
    } else {
        let color = config.color_for_tty(std::io::stdout().is_terminal());
        println!(
            "{}",
            results
                .iter()
                .map(|v| explain_node(v, color, usize::MAX))
                .collect::<Vec<_>>()
                .join("\n\n")
        );
    }
    Ok(())
}
