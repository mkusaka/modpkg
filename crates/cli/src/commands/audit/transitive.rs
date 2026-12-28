//! Rebuild a transitive advisory branch, including repairs that retire children.
use super::{AuditReport, Value, fix, history, json, query};
use modpkg_arborist::{Arborist, Error, Node, Tree};
use modpkg_config::Config;
use modpkg_node_semver::Range;
use modpkg_pacote::registry::{from_packument, pick_options};
use std::collections::{BTreeMap, btree_map::Entry};

pub(super) fn plan(
    cfg: &Config,
    arb: &Arborist,
    tree: &mut Tree,
    bulk: &Value,
    level: usize,
) -> Result<Option<(Value, bool)>, String> {
    let report = AuditReport::new(tree, cfg.get_all("omit"));
    let mut histories = BTreeMap::<String, Option<Value>>::new();
    let mut read = |name: &str| -> Result<Option<Value>, Error> {
        let entry = histories.entry(name.to_owned());
        let value = match entry {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(history(cfg, name)?),
        };
        Ok(value.clone())
    };
    let summary = report
        .calculate_with_policy(
            bulk,
            level,
            &mut read,
            |name| pick_options(cfg, name).ok()?.before,
        )
        .map_err(|e| e.to_string())?;
    let records = summary.json["vulnerabilities"].as_object().unwrap();
    let mut roots = Vec::new();
    let mut direct = BTreeMap::new();
    for (name, record) in records {
        if !record["effects"].as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        if record["fixAvailable"] != true
            || !record["fixBlockedByReleaseAge"].is_null()
            || record["range"] == "*"
        {
            return Ok(None);
        }
        if record["isDirect"] == true {
            // Preserve the direct repair planner's compatibility and
            // dependency-shape checks for mixed direct/transitive fixes.
            let Some(path) = record["nodes"][0].as_str() else {
                return Ok(None);
            };
            let Some(node) = tree.inventory.get(path) else {
                return Ok(None);
            };
            if record["nodes"].as_array().unwrap().len() != 1 || node.name != *name {
                return Ok(None);
            }
            let Some(pack) = read(name).map_err(|e| e.to_string())? else {
                return Ok(None);
            };
            let range = record["range"].as_str().unwrap();
            let avoid = Range::parse(range).map_err(|_| "EAUDIT: invalid repair range")?;
            let opts = pick_options(cfg, name)?;
            let Some(pin) = fix::choose(tree, node, &pack, &[avoid], &opts) else {
                return Ok(None);
            };
            direct.insert(name.as_str(), pin);
        }
        roots.push(name.as_str());
    }
    if roots.len() == direct.len() {
        return Ok(None);
    }
    let invalid = || Error::new("EAUDIT", "Invalid registry repair metadata");
    let resolve = |edge: &modpkg_arborist::Edge, avoid: Option<&str>| {
        // Never reinterpret local, alias, git or URL requests as registry ranges.
        Range::parse(&edge.spec).map_err(|_| invalid())?;
        let pack = read(&edge.name)?.ok_or_else(invalid)?;
        let mut opts = pick_options(cfg, &edge.name).map_err(|_| invalid())?;
        opts.avoid = avoid.map(str::to_owned);
        let wanted = direct.get(edge.name.as_str()).unwrap_or(&edge.spec);
        from_packument(&pack, &edge.name, wanted, &opts)
            .map_err(|message| Error::new("EAUDIT", message))
    };
    let draft = arb.load_audit_tree(true).map_err(|e| e.to_string())?;
    if draft.lockfile_v3().map_err(|e| e.to_string())?
        != tree.lockfile_v3().map_err(|e| e.to_string())?
    {
        return Err("EAUDIT: lockfile changed during repair".into());
    }
    let next = arb
        .build_audit_updates_with(draft, &summary, &roots, resolve)
        .map_err(|e| e.to_string())?;
    let projected = AuditReport::new(&next, cfg.get_all("omit"));
    let verification = query(cfg, &projected)?;
    let check = |data: &Value| {
        let result = projected.report(data, level).map_err(|e| e.to_string())?;
        if result.0["metadata"]["vulnerabilities"]["total"] != 0 {
            return Err(String::from("EAUDIT: transitive repair failed recheck"));
        }
        Ok(result)
    };
    check(bulk)?;
    let (checked, failed) = check(&verification)?;
    let summary = changes(cfg, tree, &next, checked)?;
    *tree = next;
    Ok(Some((summary, failed)))
}

fn changes(cfg: &Config, tree: &Tree, next: &Tree, audit: Value) -> Result<Value, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let item = |node: &Node| {
        json!({"name":node.name,"version":node.version,"path":cwd.join(&node.location)})
    };
    let mut add = Vec::new();
    let mut change = Vec::new();
    let mut remove = Vec::new();
    for (key, node) in next.inventory.iter() {
        match tree.inventory.get(key) {
            None => add.push(item(node)),
            Some(old) if old.version != node.version => {
                change.push(json!({"from":item(old),"to":item(node)}));
            }
            _ => {}
        }
    }
    for (key, node) in tree.inventory.iter() {
        if next.inventory.get(key).is_none() {
            remove.push(item(node));
        }
    }
    let funding = if cfg.get("fund") == Some("false") {
        json!(0)
    } else {
        modpkg_libnpmfund::read_tree(next)?["length"].clone()
    };
    Ok(json!({
        "added":add.len(), "add":add,
        "removed":remove.len(), "remove":remove,
        "changed":change.len(), "change":change,
        "audited":next.inventory.iter().len(),"funding":funding,"audit":audit
    }))
}
