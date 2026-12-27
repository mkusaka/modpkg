//! npm install-scripts and the standalone approval/denial commands.
#[path = "approve_scripts.rs"]
mod approve_scripts;
#[path = "deny_scripts.rs"]
mod deny_scripts;
#[cfg(test)]
mod prune_tests;
mod writer;

use modpkg_arborist::{Arborist, install_scripts::InstallScripts};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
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
    if policy.is_null() {
        *policy = json!({});
    }
    let Some(entries) = policy.as_object_mut() else {
        return removed;
    };
    entries.retain(|key, value| {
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
    let mut cli_dry = None;
    let mut pin = true;
    let mut pending = false;
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--global" | "-g" => {
                return Err("EGLOBAL: install-scripts requires a local project".into());
            }
            "--all" => all = true,
            "--dry-run" | "--dry-run=true" => cli_dry = Some(true),
            "--no-dry-run" | "--dry-run=false" => cli_dry = Some(false),
            "--allow-scripts-pin" | "--allow-scripts-pin=true" => pin = true,
            "--no-allow-scripts-pin" | "--allow-scripts-pin=false" => pin = false,
            "--allow-scripts-pending" => pending = true,
            "--ignore-scripts" => (),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unexpected argument {arg}")),
            _ => positional.push(arg.as_str()),
        }
    }
    let mode = match command {
        "approve-scripts" if pending => "ls",
        "deny-scripts" if pending => return Err("EUSAGE: use install-scripts ls".into()),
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
    let cfg = modpkg_config::Config::load(&root).map_err(|e| e.to_string())?;
    let dry = cli_dry.unwrap_or_else(|| cfg.get("dry-run") == Some("true"));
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
    let listing = matches!(mode, "ls" | "list");
    let arb = Arborist::new(&root);
    let nodes = if listing || (!all && matches!(mode, "approve" | "deny")) {
        arb.review_install_scripts()
    } else if mode == "prune" && policy.as_object().unwrap().is_empty() {
        Ok(Vec::new())
    } else {
        arb.install_scripts()
    }
    .map_err(|e| e.to_string())?;
    let summary = if mode == "prune" {
        let removed = prune(&mut policy, &nodes);
        if !json_output {
            if removed.is_empty() {
                println!("No unused allowScripts entries.");
            } else {
                let count = removed.len();
                let noun = if count == 1 { "entry" } else { "entries" };
                let verb = if dry { "Would remove" } else { "Removed" };
                println!("{verb} {count} unused allowScripts {noun}:");
            }
            for entry in &removed {
                let reason = if entry["reason"] == "not-installed" {
                    "package not installed"
                } else {
                    "no install scripts"
                };
                println!("  {} ({reason})", entry["key"].as_str().unwrap());
            }
        }
        json!({"removed":removed,"dryRun":dry})
    } else {
        use crate::utils::resolve_allow_scripts::{self, Mode};
        let resolved = resolve_allow_scripts::policy(&cfg, &root, Mode::Project)?;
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
                !node.scripts.is_empty() && node.decision(&resolved).is_none()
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
        let count: usize = groups.values().map(Vec::len).sum();
        if listing && count > 0 && !json_output {
            let phrase = if count == 1 {
                "package has"
            } else {
                "packages have"
            };
            println!(
                "{count} {phrase} install scripts blocked because they are not covered by allowScripts:"
            );
        }
        let mut touched = false;
        let mut summary = Vec::new();
        for (name, nodes) in groups {
            let changes = match mode {
                "approve" => approve_scripts::approve(&mut policy, &nodes, pin, &root),
                "deny" => deny_scripts::deny(&mut policy, &nodes, &root),
                _ => nodes
                    .iter()
                    .map(|n| json!({"key":n.pin(),"change":"pending"}))
                    .collect(),
            };
            if !json_output {
                if listing {
                    for node in nodes {
                        let events = node
                            .scripts
                            .iter()
                            .map(|(event, cmd)| {
                                format!("{event}: {}", cmd.as_str().unwrap_or_default())
                            })
                            .collect::<Vec<_>>()
                            .join("; ");
                        println!("  {} ({events})", node.pin());
                    }
                } else if !changes.is_empty() {
                    touched = true;
                    let verb = if mode == "approve" {
                        "Approved"
                    } else {
                        "Denied"
                    };
                    println!("{verb} {name}:");
                    for c in &changes {
                        println!(
                            "  {} {}",
                            c["change"].as_str().unwrap(),
                            c["key"].as_str().unwrap()
                        );
                    }
                }
            }
            summary.push(json!({"name":name,"changes":changes}));
        }
        if count > 0 && !json_output {
            if listing {
                println!(
                    "\nRun `mod install-scripts approve <pkg>` to allow, or `mod install-scripts deny <pkg>` to deny."
                );
            } else if !touched {
                println!("Nothing to {mode}; allowScripts unchanged.");
            }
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
