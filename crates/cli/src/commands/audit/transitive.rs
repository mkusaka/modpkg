//! Rebuild a transitive advisory branch, including repairs that retire children.
use super::{AuditReport, Value, history, json, query};
use modpkg_arborist::{Arborist, Error, Node, Tree};
use modpkg_config::Config;
use modpkg_node_semver::Range;
use modpkg_pacote::registry::{from_packument, pick_options};
use std::collections::BTreeMap;

pub(super) fn plan(
    cfg: &Config,
    arb: &Arborist,
    tree: &mut Tree,
    bulk: &Value,
    level: usize,
) -> Result<Option<(Value, bool)>, String> {
    let report = AuditReport::new(tree, cfg.get_all("omit"));
    let mut histories = BTreeMap::new();
    let mut read = |name: &str| -> Result<Option<Value>, Error> {
        if !histories.contains_key(name) {
            histories.insert(name.to_owned(), history(cfg, name)?);
        }
        Ok(histories[name].clone())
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
    let mut roots = records
        .iter()
        .filter(|(_, v)| v["effects"].as_array().is_some_and(Vec::is_empty));
    let Some((name, record)) = roots.next() else {
        return Ok(None);
    };
    if roots.next().is_some()
        || record["isDirect"] != false
        || record["fixAvailable"] != true
        || !record["fixBlockedByReleaseAge"].is_null()
        || record["range"] == "*"
    {
        return Ok(None);
    }
    let invalid = || Error::new("EAUDIT", "Invalid registry repair metadata");
    let resolve = |edge: &modpkg_arborist::Edge, avoid: Option<&str>| {
        // Never reinterpret local, alias, git or URL requests as registry ranges.
        Range::parse(&edge.spec).map_err(|_| invalid())?;
        let pack = read(&edge.name)?.ok_or_else(invalid)?;
        let mut opts = pick_options(cfg, &edge.name).map_err(|_| invalid())?;
        opts.avoid = avoid.map(str::to_owned);
        from_packument(&pack, &edge.name, &edge.spec, &opts)
            .map_err(|message| Error::new("EAUDIT", message))
    };
    let draft = arb.load_audit_tree(true).map_err(|e| e.to_string())?;
    if draft.lockfile_v3().map_err(|e| e.to_string())?
        != tree.lockfile_v3().map_err(|e| e.to_string())?
    {
        return Err("EAUDIT: lockfile changed during repair".into());
    }
    let next = arb
        .build_audit_transitive_update_with(draft, &summary, name, resolve)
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
