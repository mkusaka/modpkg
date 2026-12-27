//! npm/cli lib/commands/fund.js in non-interactive mode.
use modpkg_arborist::Arborist;
use modpkg_libnpmfund::{is_valid_funding, normalize_funding, read_tree_with_options};
use modpkg_node_semver::SemVer;
use modpkg_npm_package_arg::npa;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn sources(funding: &Value) -> Vec<&Value> {
    funding
        .as_array()
        .map_or(std::slice::from_ref(funding), Vec::as_slice)
        .iter()
        .filter(|v| is_valid_funding(v) && !v.is_array())
        .collect()
}
fn printable(name: &str, pkg: &Value) -> String {
    let version = pkg["version"]
        .as_str()
        .map(|v| format!("@{v}"))
        .unwrap_or_default();
    format!("{name}{version}").escape_default().to_string()
}
fn group(name: &str, pkg: &Value, groups: &mut BTreeMap<String, Vec<String>>) {
    if let Some(url) = sources(&pkg["funding"])
        .first()
        .and_then(|s| s["url"].as_str())
    {
        groups
            .entry(url.into())
            .or_default()
            .push(printable(name, pkg));
    }
    for (key, child) in pkg["dependencies"].as_object().into_iter().flatten() {
        group(key, child, groups);
    }
}
pub fn fund(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let scope = selection.scope(args);
    let (cfg, fields) = super::config::parse_options(&selection.args)?;
    if cfg.get("global") == Some("true") {
        return Err("EFUNDGLOBAL: mod fund does not support global packages".into());
    }
    let which = cfg
        .get("which")
        .map(|v| {
            v.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("EFUNDNUMBER: --which must be a positive integer")
        })
        .transpose()?;
    let root = selection
        .workspace_prefix
        .unwrap_or(super::prefix::local_prefix()?);
    let tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| e.to_string())?;
    let selected = scope.dependencies(&tree);
    if let [spec] = fields.as_slice() {
        let arg = npa(spec, &root).map_err(|e| e.to_string())?;
        let local = arg
            .name
            .as_deref()
            .and_then(|name| {
                tree.inventory
                    .query("name", Some(name))
                    .filter(|node| {
                        selected.as_ref().is_none_or(|set| {
                            set.contains(node.target.as_deref().unwrap_or(&node.location))
                        })
                    })
                    .filter_map(|node| Some((SemVer::parse(node.version.as_deref()?).ok()?, node)))
                    .max_by(|a, b| a.0.cmp(&b.0))
            })
            .map(|(_, node)| node.package.clone());
        let pkg = match local {
            Some(pkg) => pkg,
            None => super::repo::metadata(&cfg, spec)?,
        };
        let funding = normalize_funding(&pkg["funding"]);
        let sources = sources(&funding);
        if sources.is_empty() {
            return Err("ENOFUND: no valid funding method available".into());
        }
        let selected = which
            .or((sources.len() == 1).then_some(1))
            .filter(|n| *n <= sources.len());
        if selected.is_none()
            && let Some(index) = which
            && !json
        {
            println!("--which={index} is not a valid index");
        }
        let mut results = vec![];
        for (index, source) in sources.iter().enumerate() {
            if selected.is_some_and(|i| i != index + 1) {
                continue;
            }
            let prefix = source["type"]
                .as_str()
                .map(|t| format!("{} funding", t.escape_default()))
                .unwrap_or_else(|| "Funding".into());
            let title = format!("{prefix} available at the following URL");
            let url = source["url"].as_str().unwrap();
            if json {
                results.push(json!({"title":title,"url":url}));
            } else if selected.is_some() {
                println!("{title}:\n{url}");
            } else {
                println!("{}: {title}: {url}", index + 1);
            }
        }
        if json {
            println!(
                "{}",
                if selected.is_some() {
                    results.remove(0)
                } else {
                    Value::Array(results)
                }
            );
        }
        return Ok(());
    }
    if !fields.is_empty() {
        return Err("EUSAGE: mod fund [package]".into());
    }
    let info = read_tree_with_options(&tree, root.to_str(), false, selected.as_ref())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&info).unwrap());
    } else {
        let name = info["name"].as_str().unwrap_or_default();
        let mut groups = BTreeMap::new();
        group(name, &info, &mut groups);
        println!("{}", printable(name, &info));
        for (url, packages) in groups {
            println!("  {url}\n    {}", packages.join(", "));
        }
    }
    Ok(())
}
