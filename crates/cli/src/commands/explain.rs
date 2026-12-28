//! npm/cli lib/commands/explain.js and the node and edge explain methods.
use modpkg_arborist::{Arborist, Flags, Node, node::explain::Explainer};
use modpkg_cli::error_report::explain_eresolve::explain_node;
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::json;
use std::{collections::HashSet, path::Path};

pub(super) fn matches_spec(node: &Node, spec: &str) -> bool {
    if node.package_name() == spec {
        return true;
    }
    npa(spec, Path::new(".")).is_ok_and(|s| {
        matches!(s.kind, Kind::Version | Kind::Range)
            && s.name.as_deref() == Some(node.package_name())
            && node.dep_valid(&s.raw_spec)
    })
}

pub fn explain(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let scope = selection.scope(args);
    let mut args = Vec::new();
    let mut global = false;
    let mut prefix = None;
    let mut strategy = None;
    let mut color = None;
    let mut cli = std::collections::BTreeMap::new();
    let mut iter = selection.args.iter().peekable();
    while let Some(arg) = iter.next() {
        if super::ls::dependency_option(arg, &mut iter, &mut cli)? {
            continue;
        }
        match arg.as_str() {
            "--global" | "-g" => {
                global = true;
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
            "--json" | "--json=true" | "--json=false" | "--no-json" | "--silent" | "-s" => continue,
            "--color" | "--color=always" | "--color=true" => {
                color = Some(true);
                continue;
            }
            "--no-color" | "--color=false" => {
                color = Some(false);
                continue;
            }
            _ => {}
        }
        if arg == "--install-strategy" {
            strategy = Some(
                iter.next()
                    .ok_or("EUSAGE: missing install strategy")?
                    .as_str(),
            );
        } else if let Some(value) = arg.strip_prefix("--install-strategy=") {
            strategy = Some(value);
        } else if arg.starts_with('-') {
            return Err("EUSAGE: explain <package-spec> ...".into());
        } else {
            args.push(arg.as_str());
        }
    }
    if args.is_empty() {
        return Err("EUSAGE: explain <package-spec> ...".into());
    }
    // npm explain passes npm.prefix directly to Arborist, even on Unix
    // where query instead resolves the parent of npm.dir.
    let root = if global {
        if selection.workspace_prefix.is_some() {
            return Err("EUSAGE: Workspaces not supported for global packages".into());
        }
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let config = modpkg_config::Config::load(&cwd).map_err(|e| e.to_string())?;
        cwd.join(
            prefix
                .or_else(|| config.get("prefix"))
                .ok_or("EUSAGE: missing global prefix")?,
        )
    } else {
        selection
            .workspace_prefix
            .clone()
            .unwrap_or_else(|| selection.targets[0].1.clone())
    };
    let arborist = Arborist::new(&root);
    let mut tree = if global {
        arborist.load_actual_force()
    } else {
        arborist.load_actual()
    }
    .map_err(|e| e.to_string())?;
    let config = modpkg_config::Config::load_with_cli(&root, &cli).map_err(|e| e.to_string())?;
    if global {
        super::query::global_edges(&mut tree)?;
    } else if strategy.or_else(|| config.get("install-strategy")) == Some("linked") {
        tree.synthesize_workspace_links()
            .map_err(|e| e.to_string())?;
    }
    let allowed = scope.dependencies(&tree);
    let flags = tree.calc_dep_flags(Flags::default());
    let bundled = tree.bundled_locations();
    let mut results = Vec::new();
    let mut selected = HashSet::new();
    let explain = Explainer::new(&tree, &root);
    for &arg in &args {
        let path = Path::new(arg);
        // macOS resolves /var to /private/var. Windows canonical paths may
        // acquire a verbatim prefix, so canonicalize both sides together.
        let canonical = path
            .is_absolute()
            .then(|| path.canonicalize().ok())
            .flatten();
        let canonical_root = canonical.as_ref().and_then(|_| root.canonicalize().ok());
        let path = canonical
            .as_deref()
            .zip(canonical_root.as_deref())
            .and_then(|(absolute, base)| absolute.strip_prefix(base).ok())
            .unwrap_or(path);
        let loc = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let loc = loc.trim_start_matches("./").trim_end_matches('/');
        for (location, node) in tree.inventory.iter() {
            if allowed.as_ref().is_some_and(|set| !set.contains(location)) {
                continue;
            }
            if !(matches_spec(node, arg) || location == loc) || !selected.insert(location) {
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
                result["overridden"] = json!(false);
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
            serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?
        );
    } else {
        let color = color.unwrap_or(config.get("color") == Some("always"));
        println!(
            "{}",
            results
                .iter()
                .map(|v| {
                    if v["name"].is_null() {
                        "the root project".to_owned()
                    } else {
                        explain_node(v, color, usize::MAX)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        );
    }
    Ok(())
}
