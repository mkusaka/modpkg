//! QuerySelectorItem and simple selectors from npm/cli lib/commands/query.js.
use modpkg_arborist::{Arborist, Flags, Node};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn matches(n: &Node, f: Flags, key: &str) -> Result<bool, String> {
    Ok(match key {
        "*" => true,
        ":root" | ":scope" => n.location.is_empty(),
        ".dev" => f.dev,
        ".prod" => !f.dev && !f.extraneous,
        ".optional" => f.optional,
        ".peer" => f.peer,
        ":extraneous" => f.extraneous,
        ":link" => n.target.is_some(),
        k if k.starts_with('#') && !k.contains([' ', ':', '[']) => n.name == k[1..],
        k if k.starts_with('[') && k.ends_with(']') => {
            let inner = &k[1..k.len() - 1];
            if let Some((key, value)) = inner.split_once('=') {
                n.package[key].as_str() == Some(value.trim_matches(['\'', '"']))
            } else {
                n.package.get(inner).is_some()
            }
        }
        _ => return Err(format!("ENOTSUP: unsupported selector {key}")),
    })
}
pub fn query(args: &[String], _json: bool) -> Result<(), String> {
    let mut frozen = false;
    let mut selector = None;
    for arg in args {
        if arg == "--package-lock-only" {
            frozen = true
        } else if selector.replace(arg).is_some() {
            return Err("EUSAGE: query <selector>".into());
        }
    }
    let selector = selector.ok_or("EUSAGE: query <selector>")?;
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let arb = Arborist::new(&root);
    let tree = if frozen {
        arb.load_virtual()
    } else {
        arb.load_actual()
    }
    .map_err(|e| e.to_string())?;
    let flags = tree.calc_dep_flags(Flags::default());
    let mut items = BTreeMap::new();
    for key in selector.split(',') {
        let key = key.trim();
        let (direct, key) = key
            .strip_prefix(":root")
            .and_then(|s| s.trim_start().strip_prefix('>'))
            .map_or((false, key), |k| (true, k.trim()));
        for (loc, n) in tree.inventory.iter() {
            let f = flags[loc];
            if !matches(n, f, key)?
                || (direct && !n.edges_in.iter().any(|(from, _)| from.is_empty()))
            {
                continue;
            }
            let real = n.target.as_deref().unwrap_or(loc);
            let mut item = n.package.clone();
            let id = format!(
                "{}@{}",
                n.package_name(),
                n.version.as_deref().unwrap_or_default()
            );
            item["_id"] = json!(id);
            item["pkgid"] = json!(id);
            item["location"] = json!(real);
            item["path"] = json!(if real.is_empty() {
                root.clone()
            } else {
                root.join(real)
            });
            item["realpath"] = item["path"].clone();
            item["resolved"] = n.package["resolved"].clone();
            item["from"] = json!(n.edges_in.iter().map(|(p, _)| p).collect::<Vec<_>>());
            item["to"] = json!(
                n.edges_out
                    .values()
                    .filter_map(|e| e.to.as_ref())
                    .collect::<Vec<_>>()
            );
            item["dev"] = json!(f.dev);
            item["inBundle"] = json!(n.package["inBundle"] == true);
            item["deduped"] = json!(false);
            item["overridden"] = json!(false);
            item["queryContext"] = json!({});
            items.insert(real.to_owned(), item);
        }
    }
    let values: Vec<Value> = items.into_values().collect();
    println!("{}", serde_json::to_string_pretty(&values).unwrap());
    Ok(())
}
