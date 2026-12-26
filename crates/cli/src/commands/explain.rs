//! npm/cli lib/commands/explain.js and the node and edge explain methods.
use modpkg_arborist::{Arborist, EdgeType, Flags, Node, Tree};
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::{Value, json};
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

fn edge_type(kind: EdgeType) -> &'static str {
    match kind {
        EdgeType::Prod => "prod",
        EdgeType::Dev => "dev",
        EdgeType::Optional => "optional",
        EdgeType::Peer => "peer",
        EdgeType::PeerOptional => "peerOptional",
        EdgeType::Workspace => "workspace",
    }
}

fn explain_node(
    tree: &Tree,
    node: &Node,
    root: &Path,
    seen: &mut HashSet<String>,
    budget: &mut usize,
) -> Result<Value, String> {
    if seen.len() > 100 || *budget == 0 {
        return Err("E2BIG: dependency explanation too large".into());
    }
    *budget -= 1;
    if node.location.is_empty() {
        return Ok(json!({"location":root}));
    }
    let mut result = json!({"name":if node.is_top() {node.package_name()} else {&node.name}});
    if let Some(version) = &node.version {
        result["version"] = json!(version);
    }
    if !seen.insert(node.location.clone()) {
        return Ok(result);
    }
    result["location"] = json!(node.location);
    result["isWorkspace"] = match tree
        .root()
        .and_then(|root| root.edges_out.get(node.package_name()))
    {
        Some(edge) if edge.kind == EdgeType::Workspace => {
            match edge.to.as_deref().and_then(|loc| tree.inventory.get(loc)) {
                Some(link) => json!(
                    link.location == node.location || link.target.as_ref() == Some(&node.location)
                ),
                None => Value::Null,
            }
        }
        _ => json!(false),
    };
    let mut dependents = Vec::new();
    for (source, key) in &node.edges_in {
        let Some(parent) = tree.inventory.get(source) else {
            continue;
        };
        let Some(edge) = parent.edges_out.get(key) else {
            continue;
        };
        let valid = tree.edge_valid(edge);
        if !valid && !source.is_empty() {
            continue;
        }
        let mut why = json!({"type":edge_type(edge.kind),"name":edge.name,"spec":edge.spec});
        if edge.kind == EdgeType::Workspace
            && let Some(path) = edge.spec.strip_prefix("file:")
        {
            why["spec"] = json!(format!("file:{}", root.join(path).display()));
        }
        if parent.bundles(&edge.name) {
            why["bundled"] = json!(true);
        }
        if edge.spec != edge.raw_spec {
            why["rawSpec"] = json!(edge.raw_spec);
            why["overridden"] = json!(true);
        }
        if !valid {
            why["error"] = json!("INVALID");
        }
        why["from"] = explain_node(tree, parent, root, seen, budget)?;
        dependents.push(why);
    }
    result["dependents"] = Value::Array(dependents);
    if node.is_top() {
        let mut links = vec![];
        for (_, link) in tree
            .inventory
            .iter()
            .filter(|(_, n)| n.target.as_ref() == Some(&node.location))
        {
            links.push(explain_node(tree, link, root, seen, budget)?);
        }
        if !links.is_empty() {
            result["linksIn"] = Value::Array(links);
        }
    }
    seen.remove(&node.location);
    Ok(result)
}

fn human(node: &Value, depth: usize) -> String {
    let indent = "  ".repeat(depth);
    let mut text = if let Some(name) = node["name"].as_str() {
        format!("{}@{}", name, node["version"].as_str().unwrap_or_default())
    } else {
        return "the root project".into();
    };
    if node["extraneous"] == true {
        text.push_str(" extraneous");
    }
    if node["dev"] == true {
        text.push_str(" dev");
    }
    if let Some(loc) = node["location"].as_str() {
        text.push_str(&format!("\n{indent}{loc}"));
    }
    if let Some(edges) = node["dependents"].as_array() {
        for edge in edges {
            let kind = edge["type"].as_str().unwrap_or_default();
            let role = if kind == "prod" {
                String::new()
            } else {
                format!("{kind} ")
            };
            text.push_str(&format!(
                "\n{indent}  {role}{}@{} from {}",
                edge["name"].as_str().unwrap_or_default(),
                edge["spec"],
                human(&edge["from"], depth + 1)
            ));
        }
    }
    text
}

pub fn explain(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let scope = selection.scope(args);
    let mut args = Vec::new();
    let mut strategy = None;
    let mut iter = selection.args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--install-strategy" {
            strategy = Some(
                iter.next()
                    .ok_or("EUSAGE: missing install strategy")?
                    .as_str(),
            );
        } else if let Some(value) = arg.strip_prefix("--install-strategy=") {
            strategy = Some(value);
        } else {
            args.push(arg.as_str());
        }
    }
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        return Err("EUSAGE: explain <package-spec> ...".into());
    }
    let root = selection
        .workspace_prefix
        .clone()
        .unwrap_or_else(|| selection.targets[0].1.clone());
    let mut tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| e.to_string())?;
    let config = modpkg_config::Config::load(&root).map_err(|e| e.to_string())?;
    if strategy.or_else(|| config.get("install-strategy")) == Some("linked") {
        tree.synthesize_workspace_links()
            .map_err(|e| e.to_string())?;
    }
    let allowed = scope.dependencies(&tree);
    let flags = tree.calc_dep_flags(Flags::default());
    let bundled = tree.bundled_locations();
    let mut results = Vec::new();
    let mut selected = HashSet::new();
    let mut budget = 100_000;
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
            let mut result = explain_node(&tree, node, &root, &mut HashSet::new(), &mut budget)?;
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
        println!(
            "{}",
            results
                .iter()
                .map(|v| human(v, 0))
                .collect::<Vec<_>>()
                .join("\n\n")
        );
    }
    Ok(())
}
