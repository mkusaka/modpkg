//! npm install-scripts and the standalone approval/denial commands.
#[path = "approve_scripts.rs"]
mod approve_scripts;
#[path = "deny_scripts.rs"]
mod deny_scripts;

use modpkg_arborist::{Arborist, install_scripts::InstallScripts};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn project() -> Result<PathBuf, String> {
    let prefix = super::prefix::local_prefix()?;
    for parent in prefix.ancestors().skip(1) {
        if !parent.join("package.json").is_file() {
            continue;
        }
        let root = PackageJson::load(parent)?;
        if root.content.get("workspaces").is_some()
            && modpkg_map_workspaces::map_workspaces(&root.content, parent, &[])
                .map_err(|e| e.to_string())?
                .values()
                .any(|path| path == &prefix)
        {
            return Ok(parent.to_owned());
        }
    }
    Ok(prefix)
}

fn prune(policy: &mut Value, nodes: &[InstallScripts]) -> Vec<Value> {
    let mut removed = Vec::new();
    policy.as_object_mut().unwrap().retain(|key, value| {
        let Ok(spec) = npa(key, Path::new(".")) else {
            return true;
        };
        if !matches!(
            spec.kind,
            Kind::File | Kind::Directory | Kind::Version | Kind::Range
        ) || !value.is_boolean()
        {
            return true;
        }
        let single = json!({(key):value});
        let mut reason = "not-installed";
        for node in nodes {
            if node.decision(&single).is_some() {
                if !node.scripts.is_empty() {
                    return true;
                }
                reason = "no-scripts";
            }
        }
        removed.push(json!({"key":key,"value":value,"reason":reason}));
        false
    });
    removed
}

fn matches(node: &InstallScripts, arg: &str) -> bool {
    let Ok(spec) = npa(arg, Path::new(".")) else {
        return false;
    };
    if spec.name.as_deref() != Some(&node.name) {
        return false;
    }
    match spec.kind {
        Kind::Version | Kind::Range => spec.fetch_spec.as_deref().is_some_and(|s| {
            s == "*"
                || node
                    .version
                    .as_ref()
                    .is_some_and(|v| modpkg_node_semver::satisfies(v, s))
        }),
        Kind::Tag => true,
        _ => false,
    }
}

pub fn run(command: &str, args: &[String], json_output: bool) -> Result<(), String> {
    let mut all = false;
    let mut dry = false;
    let mut pin = true;
    let mut pending = false;
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--global" | "-g" => {
                return Err("EGLOBAL: install-scripts requires a local project".into());
            }
            "--all" => all = true,
            "--dry-run" => dry = true,
            "--allow-scripts-pin" => pin = true,
            "--no-allow-scripts-pin" => pin = false,
            "--allow-scripts-pending" => pending = true,
            "--ignore-scripts" => (),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unexpected argument {arg}")),
            _ => positional.push(arg.as_str()),
        }
    }
    let mode = match command {
        "approve-scripts" if pending => "ls",
        _ if pending => return Err("EUSAGE: use install-scripts ls".into()),
        "approve-scripts" => "approve",
        "deny-scripts" => "deny",
        _ if !positional.is_empty() => positional.remove(0),
        _ => return Err("EUSAGE: install-scripts <approve|deny|ls|prune>".into()),
    };
    match mode {
        "ls" | "list" | "prune" if !all && positional.is_empty() => (),
        "approve" | "deny" if all || !positional.is_empty() => (),
        _ => return Err("EUSAGE: invalid install-scripts arguments".into()),
    }
    let root = project()?;
    let mut pkg = PackageJson::load(&root)?;
    let mut policy = pkg
        .content
        .get("allowScripts")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !policy.is_object() {
        return Err("EINVALIDPACKAGEDATA: expected allowScripts object".into());
    }
    let original = policy.clone();
    let nodes = Arborist::new(&root)
        .install_scripts()
        .map_err(|e| e.to_string())?;
    let listing = matches!(mode, "ls" | "list");
    let summary = if mode == "prune" {
        let removed = prune(&mut policy, &nodes);
        if !json_output {
            if removed.is_empty() {
                println!("No unused allowScripts entries.");
            }
            for entry in &removed {
                println!(
                    "{} {} ({})",
                    if dry { "Would remove" } else { "Removed" },
                    entry["key"].as_str().unwrap(),
                    entry["reason"].as_str().unwrap()
                );
            }
        }
        json!({"removed":removed,"dryRun":dry})
    } else {
        let mut groups: BTreeMap<&str, Vec<&InstallScripts>> = BTreeMap::new();
        if !listing && !all {
            let missing: Vec<_> = positional
                .iter()
                .copied()
                .filter(|arg| !nodes.iter().any(|n| matches(n, arg)))
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "ENOMATCH: No installed packages match: {}",
                    missing.join(", ")
                ));
            }
        }
        for node in &nodes {
            let wanted = if listing || all {
                !node.scripts.is_empty() && node.decision(&policy).is_none()
            } else {
                positional.iter().any(|arg| matches(node, arg))
            };
            if wanted {
                groups
                    .entry(if listing { &node.name } else { &node.key })
                    .or_default()
                    .push(node);
            }
        }
        if groups.is_empty() && !json_output {
            println!("No packages with unreviewed install scripts.");
        }
        let mut summary = Vec::new();
        for (name, nodes) in groups {
            let changes = match mode {
                "approve" => approve_scripts::approve(&mut policy, name, &nodes, pin),
                "deny" => deny_scripts::deny(&mut policy, name),
                _ => nodes
                    .iter()
                    .map(|n| json!({"key":n.pin(),"change":"pending"}))
                    .collect(),
            };
            if !json_output {
                if listing {
                    for node in nodes {
                        println!("  {} ({})", node.pin(), Value::Object(node.scripts.clone()));
                    }
                } else {
                    for c in &changes {
                        println!(
                            "{} {}",
                            c["change"].as_str().unwrap(),
                            c["key"].as_str().unwrap()
                        );
                    }
                }
            }
            summary.push(json!({"name":name,"changes":changes}));
        }
        Value::Array(summary)
    };
    if !dry && !listing && original != policy {
        if policy.as_object().unwrap().is_empty() {
            pkg.content
                .as_object_mut()
                .unwrap()
                .shift_remove("allowScripts");
        } else {
            pkg.content["allowScripts"] = policy;
        }
        pkg.save().map_err(|e| e.to_string())?;
    }
    if json_output {
        println!("{}", json!({"allowScripts":summary}));
    }
    Ok(())
}
