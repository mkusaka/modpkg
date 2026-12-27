//! Ancestor replacement path of npm/cli dedupe and find-dupes.
use super::{ci, install};
use crate::utils::reify_output;
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{fs, path::Path};
pub fn dedupe(args: &[String], json: bool, find: bool) -> Result<(), String> {
    let started = std::time::Instant::now();
    if args.iter().any(|a| {
        matches!(
            a.as_str(),
            "-g" | "--global" | "--global=true" | "--location=global"
        )
    }) {
        return Err("EDEDUPEGLOBAL: dedupe does not work in global mode".into());
    }
    let dry = find || args.iter().any(|a| a == "--dry-run");
    let lock_only = args.iter().any(|a| a == "--package-lock-only");
    let rest: Vec<_> = args
        .iter()
        .filter(|a| !matches!(a.as_str(), "--dry-run" | "--package-lock-only"))
        .cloned()
        .collect();
    let cfg = ci::config(&rest)?;
    if cfg.get("global") == Some("true") {
        return Err("EDEDUPEGLOBAL: dedupe does not work in global mode".into());
    }
    let arb = Arborist::new(".");
    let path = Path::new("package-lock.json");
    if path.is_symlink() {
        return Err("Refusing to read a symlinked lockfile".into());
    }
    let has_lock = path.try_exists().map_err(|e| e.to_string())?;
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
    let show_diff = !silent && !json && (dry || cfg.get("long") == Some("true"));
    // Normal installs only require the counts. Save the minimal old identity
    // needed to report paths after in-place promotion and removal.
    let before = (show_diff || json).then(|| {
        tree.inventory
            .iter()
            .map(|(loc, n)| (loc.to_owned(), (n.name.clone(), n.version.clone())))
            .collect::<BTreeMap<_, _>>()
    });
    let removed = tree.dedupe().map_err(|e| e.to_string())?;
    let (added, hoisted, changed) = tree.hoist_with_changes().map_err(|e| e.to_string())?;
    let removed = removed + hoisted;
    let funding = if !silent && cfg.get("fund") != Some("false") {
        modpkg_libnpmfund::read_tree_with_options(&tree, None, true, None)?["length"]
            .as_u64()
            .unwrap_or(0)
    } else {
        0
    };
    let mut lines = Vec::new();
    let (mut add, mut remove) = (Vec::new(), Vec::new());
    let mut change = Vec::new();
    if let Some(before) = before
        && removed > 0
    {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let mut record =
            |verb: &str, loc: &str, name: &str, version: Option<&str>, items: &mut Vec<Value>| {
                if show_diff {
                    lines.push(format!("{verb} {name} {}", version.unwrap_or("undefined")));
                }
                if json {
                    let mut item = json!({"name":name,"path":cwd.join(loc)});
                    if let Some(v) = version {
                        item["version"] = v.into();
                    }
                    items.push(item);
                }
            };
        for (loc, node) in tree.inventory.iter() {
            let version = node.version.as_deref();
            match before.get(loc) {
                None => record("add", loc, &node.name, version, &mut add),
                Some((_, old)) if *old != node.version => {
                    record("change", loc, &node.name, version, &mut change);
                }
                _ => {}
            }
        }
        for (loc, (name, version)) in before {
            if tree.inventory.get(&loc).is_none() {
                record("remove", &loc, &name, version.as_deref(), &mut remove);
            }
        }
    }
    if !dry && removed > 0 {
        if !has_lock && lock_only {
            return Err("ENOLOCK: dedupe requires a package-lock.json to reify changes".into());
        }
        let lock = tree.lockfile().map_err(|e| e.to_string())?;
        let reference = fs::read(if has_lock {
            path
        } else {
            Path::new("package.json")
        })
        .map_err(|e| e.to_string())?;
        let text = Shrinkwrap::render(&lock, &reference).map_err(|e| e.to_string())?;
        let tmp = install::stage("package-lock.json", &text)?;
        if !lock_only {
            ci::reify_quiet(&cfg, Some(tree), false, true, "dedupe")?;
        }
        tmp.persist("package-lock.json")
            .map_err(|e| e.to_string())?;
    }
    if silent {
        return Ok(());
    }
    if json {
        println!(
            "{}",
            reify_output::json_summary(add, remove, change, 0, funding, None)
        );
    } else {
        for line in lines.into_iter().rev() {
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
