//! QuerySelectorItem and query execution from npm/cli lib/commands/query.js.
use modpkg_arborist::Arborist;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn query(args: &[String], _json: bool) -> Result<(), String> {
    let selection = super::workspaces::select_implicit(args)?;
    let mut frozen = false;
    let mut expected = None;
    let mut count = None;
    let mut selector = None;
    let mut args = selection.args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--package-lock-only" | "--package-lock-only=true" => frozen = true,
            "--expect-results" | "--expect-results=true" => expected = Some(true),
            "--no-expect-results" | "--expect-results=false" => expected = Some(false),
            flag if flag == "--expect-result-count"
                || flag.starts_with("--expect-result-count=") =>
            {
                count = Some(
                    flag.split_once('=')
                        .map(|(_, v)| v)
                        .or_else(|| args.next().map(String::as_str))
                        .and_then(|v| v.parse::<usize>().ok())
                        .ok_or("EUSAGE: expected result count")?,
                );
            }
            _ if arg.starts_with('-') || selector.is_some() => {
                return Err("EUSAGE: query <selector>".into());
            }
            _ => selector = Some(arg.as_str()),
        }
    }
    let selector = selector.ok_or("EUSAGE: query <selector>")?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let root = if let Some(root) = &selection.workspace_prefix {
        root.clone()
    } else if frozen && cwd.join("package-lock.json").is_file() {
        cwd
    } else {
        super::prefix::local_prefix()?
    };
    let arb = Arborist::new(&root);
    let tree = if frozen {
        arb.load_virtual()
    } else {
        arb.load_actual()
    }
    .map_err(|e| e.to_string())?;
    let mut items = BTreeMap::new();
    for (workspace, path) in &selection.targets {
        let scope = if workspace.is_none() {
            String::new()
        } else {
            path.strip_prefix(&root)
                .map_err(|_| "EWORKSPACES: workspace outside project")?
                .to_string_lossy()
                .replace('\\', "/")
        };
        for result in tree
            .query_selector_all(selector, &scope)
            .map_err(|e| e.to_string())?
        {
            let node = &result.node;
            let n = node
                .target
                .as_ref()
                .and_then(|t| tree.inventory.get(t))
                .unwrap_or(node);
            let real = &n.location;
            let mut item = n.package.clone();
            let id = format!(
                "{}@{}",
                n.package_name(),
                n.version.as_deref().unwrap_or_default()
            );
            item["_id"] = json!(id);
            item["pkgid"] = if !real.is_empty() && !n.is_top() && n.name != n.package_name() {
                json!(format!("{}@npm:{id}", n.name))
            } else {
                json!(id)
            };
            if !result.missing {
                item["location"] = json!(real);
                item["path"] = json!(if real.is_empty() {
                    root.clone()
                } else {
                    root.join(real)
                });
            } else {
                item["path"] = Value::Null;
            }
            item["realpath"] = item["path"].clone();
            item["resolved"] = n.package["resolved"].clone();
            item["from"] = json!(n.edges_in.iter().map(|(p, _)| p).collect::<Vec<_>>());
            item["to"] = json!(
                n.edges_out
                    .values()
                    .filter_map(|edge| edge.to.as_ref())
                    .collect::<Vec<_>>()
            );
            item["dev"] = json!(result.missing || result.flags.dev);
            item["inBundle"] = json!(n.package["inBundle"] == true);
            item["deduped"] = json!(false);
            item["overridden"] = json!(result.overridden);
            item["queryContext"] = if result.missing {
                json!({"missing":true})
            } else {
                json!({})
            };
            let key = if result.missing {
                format!("\0{}:{id}", n.edges_in[0].0)
            } else {
                real.clone()
            };
            items.insert(key, item);
        }
    }
    let values: Vec<_> = items.into_values().collect();
    println!("{}", serde_json::to_string_pretty(&values).unwrap());
    if expected == Some(values.is_empty()) || count.is_some_and(|n| n != values.len()) {
        return Err(format!(
            "EQUERYRESULTS: unexpected result count: {}",
            values.len()
        ));
    }
    Ok(())
}
