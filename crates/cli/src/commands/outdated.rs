//! Port of npm/cli lib/commands/outdated.js for local registry dependencies.
use modpkg_arborist::{Arborist, EdgeType};
use modpkg_npm_package_arg::resolve;
use modpkg_npm_pick_manifest::pick_manifest;
use modpkg_pacote::registry::{packument, pick_options};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::Path};

struct Entry {
    name: String,
    location: String,
    data: Value,
}
fn text<'a>(d: &'a Value, k: &str) -> &'a str {
    d[k].as_str().unwrap_or("")
}
fn output(rows: Vec<Entry>, json: bool, long: bool, parseable: bool) {
    if json {
        let mut result = Map::new();
        for row in rows {
            if let Some(old) = result.get_mut(&row.name) {
                if !old.is_array() {
                    *old = Value::Array(vec![old.take()]);
                }
                old.as_array_mut().unwrap().push(row.data);
            } else {
                result.insert(row.name, row.data);
            }
        }
        println!("{}", serde_json::to_string_pretty(&result).unwrap());
        return;
    }
    if rows.is_empty() {
        return;
    }
    if !parseable {
        print!("Package  Current  Wanted  Latest  Location  Depended by");
        if long {
            print!("  Package Type  Homepage  Depended By Location");
        }
        println!();
    }
    for row in rows {
        let d = &row.data;
        let name = &row.name;
        let current = text(d, "current");
        let wanted = text(d, "wanted");
        let latest = text(d, "latest");
        let dependent = text(d, "dependent");
        let sep = if parseable { ":" } else { "  " };
        if parseable {
            let current = if current.is_empty() {
                "MISSING".into()
            } else {
                format!("{name}@{current}")
            };
            print!(
                "{}:{name}@{wanted}:{current}:{name}@{latest}:{dependent}",
                text(d, "location")
            );
        } else {
            let current = if current.is_empty() {
                "MISSING"
            } else {
                current
            };
            print!(
                "{name}  {current}  {wanted}  {latest}  {}  {dependent}",
                row.location
            );
        }
        if long {
            for k in ["type", "homepage", "dependedByLocation"] {
                print!("{sep}{}", text(d, k));
            }
        }
        println!();
    }
}

pub fn outdated(args: &[String], json: bool) -> Result<(), String> {
    let mut rest = vec![];
    let (mut long, mut parseable, mut all) = (false, false, false);
    for arg in args {
        match arg.as_str() {
            "--long" | "-l" => long = true,
            "--parseable" | "-p" => parseable = true,
            "--all" | "-a" => all = true,
            _ => rest.push(arg.clone()),
        }
    }
    let (cfg, names) = super::config::parse_options(&rest)?;
    if cfg.get("global") == Some("true") {
        return Err("ENOTSUP: global outdated".into());
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let tree = Arborist::new(&cwd)
        .load_actual()
        .map_err(|e| e.to_string())?;
    let mut docs = HashMap::new();
    let mut rows = vec![];
    for (_, source) in tree.inventory.iter() {
        if !all && names.is_empty() && !source.is_top() {
            continue;
        }
        for edge in source.edges_out.values() {
            if !names.is_empty() && !names.contains(&edge.name) {
                continue;
            }
            let node = edge
                .to
                .as_deref()
                .and_then(|location| tree.inventory.get(location));
            if node.is_none() && (edge.kind != EdgeType::Prod || !names.is_empty()) {
                continue;
            }
            let kind = if edge.optional() {
                "optional"
            } else if edge.peer() {
                "peer"
            } else if edge.kind == EdgeType::Dev {
                "dev"
            } else {
                "prod"
            };
            if cfg.get_all("omit").iter().any(|s| s == kind) {
                continue;
            }
            let Ok(spec) = resolve(Some(&edge.name), &edge.spec, Path::new(".")) else {
                continue;
            };
            if spec.registry != Some(true) {
                continue;
            }
            let target = spec.sub_spec.as_deref().unwrap_or(&spec);
            let Some(escaped) = &target.escaped_name else {
                continue;
            };
            let Some(target_name) = target.name.as_deref() else {
                continue;
            };
            let label = if spec.sub_spec.is_some() {
                edge.spec.replacen("npm", &edge.name, 1)
            } else {
                edge.name.clone()
            };
            let url = format!(
                "{}/{}",
                cfg.registry_for(target_name).trim_end_matches('/'),
                escaped
            );
            let pack = docs
                .entry(url.clone())
                .or_insert_with(|| packument(&url, &cfg));
            let pack = match pack {
                Ok(p) => p,
                Err(e) if e.starts_with("E403:") || e.starts_with("E404:") => continue,
                Err(e) => return Err(e.clone()),
            };
            let opts = pick_options(&cfg, target_name)?;
            let select = |s| pick_manifest(pack, s, &opts);
            let (wanted, latest) =
                match select(&target.raw_spec).and_then(|w| select("*").map(|l| (w, l))) {
                    Ok(pair) => pair,
                    Err(e) if matches!(e.code, "ETARGET" | "E403" | "E404") => continue,
                    Err(e) => return Err(e.to_string()),
                };
            let current = node.and_then(|n| n.version.as_deref());
            if current.is_some()
                && current == wanted["version"].as_str()
                && wanted["version"] == latest["version"]
            {
                continue;
            }
            let dependent = if source.name.is_empty() {
                "global"
            } else {
                &source.name
            };
            let mut data = json!({"wanted":wanted["version"],"latest":latest["version"],"dependent":dependent});
            if let Some(v) = current {
                data["current"] = v.into();
            }
            if let Some(n) = node {
                data["location"] = cwd.join(&n.location).display().to_string().into();
            }
            if long {
                data["type"] = if kind == "prod" {
                    "dependencies".into()
                } else {
                    format!("{kind}Dependencies").into()
                };
                if let Some(h) = pack.get("homepage") {
                    data["homepage"] = h.clone();
                }
                data["dependedByLocation"] = if source.name.is_empty() {
                    "global"
                } else {
                    &source.location
                }
                .into();
            }
            rows.push(Entry {
                name: label,
                location: node.map_or_else(|| "-".into(), |n| n.location.clone()),
                data,
            });
        }
    }
    rows.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| text(&a.data, "dependent").cmp(text(&b.data, "dependent")))
    });
    let has_updates = !rows.is_empty();
    output(rows, json, long, parseable);
    if has_updates {
        std::process::exit(1)
    }
    Ok(())
}
