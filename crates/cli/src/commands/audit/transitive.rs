//! Rebuild a transitive advisory branch, including repairs that retire children.
use super::super::workspaces::Scope;
use super::{AuditReport, Value, fix, history, json, query};
use modpkg_arborist::{Arborist, Error, Node, Tree, audit_report::AuditOptions};
use modpkg_config::Config;
use modpkg_node_semver::Range;
use modpkg_pacote::registry::{from_packument, pick_options};
use std::collections::{BTreeMap, HashSet, btree_map::Entry};

fn scoped_report<'a>(cfg: &'a Config, tree: &'a Tree, scope: &Scope) -> AuditReport<'a> {
    let selected = scope.dependencies(tree);
    let options = AuditOptions {
        omit: cfg.get_all("omit"),
        ..Default::default()
    };
    AuditReport::with_selection(Some(tree), options, |key| {
        selected.as_ref().is_none_or(|set| set.contains(key))
    })
}

// A hoisted package may belong to both a selected and an unselected branch.
// Validate everything reachable from excluded root edges, including links.
fn check_retained(scope: &Scope, tree: &Tree, next: &Tree) -> Result<(), String> {
    if !scope.filtered() {
        return Ok(());
    }
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    for edge in tree.root().unwrap().edges_out.values() {
        if !scope.accepts(edge) {
            pending.extend(edge.to.as_deref());
        }
    }
    let conflict = "EAUDIT: repair would modify an unselected dependency";
    while let Some(key) = pending.pop() {
        if !seen.insert(key) {
            continue;
        }
        let old = tree.inventory.get(key).ok_or(conflict)?;
        let new = next.inventory.get(key).ok_or(conflict)?;
        if old.version != new.version
            || old.target != new.target
            || old.package["integrity"] != new.package["integrity"]
            || old.package["resolved"] != new.package["resolved"]
        {
            return Err(conflict.into());
        }
        pending.extend(old.target.as_deref());
        for (name, edge) in &old.edges_out {
            if new.edges_out.get(name).and_then(|e| e.to.as_deref()) != edge.to.as_deref() {
                return Err(conflict.into());
            }
            pending.extend(edge.to.as_deref());
        }
    }
    Ok(())
}

pub(super) fn plan(
    cfg: &Config,
    arb: &Arborist,
    tree: &mut Tree,
    bulk: &Value,
    level: usize,
    scope: &Scope,
) -> Result<Option<(Value, bool)>, String> {
    let report = scoped_report(cfg, tree, scope);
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
        let parent = record["via"]
            .as_array()
            .is_some_and(|items| items.iter().any(Value::is_string));
        if record["isDirect"] == true && !(scope.filtered() && parent) {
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
    if roots.is_empty() || !scope.filtered() && roots.len() == direct.len() {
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
    check_retained(scope, tree, &next)?;
    let projected = scoped_report(cfg, &next, scope);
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
