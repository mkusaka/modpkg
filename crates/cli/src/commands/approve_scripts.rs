//! Pinned allow entries from lib/utils/allow-scripts-writer.js.
use super::*;
pub(super) fn approve(
    policy: &mut Value,
    name: &str,
    nodes: &[&InstallScripts],
    pin: bool,
) -> Vec<Value> {
    let mut changes = Vec::new();
    if nodes
        .iter()
        .any(|node| node.decision(policy) == Some(false))
        || policy.as_object().unwrap().iter().any(|(key, value)| {
            value == false
                && npa(key, Path::new(".")).is_ok_and(|spec| {
                    spec.name.as_deref() == Some(name)
                        && matches!(spec.kind, Kind::Tag | Kind::Range | Kind::Version)
                })
        })
    {
        eprintln!("mod warn {name} is denied. Remove the deny entry before approving it.");
        return changes;
    }
    if pin && nodes.iter().any(|node| node.resolved.is_none()) {
        eprintln!(
            "mod warn {name} has no \"resolved\" URL. Approving by name covers all versions."
        );
    }
    let pin = pin && nodes.iter().all(|n| n.version.is_some());
    let keys: BTreeSet<_> = nodes
        .iter()
        .map(|n| if pin { n.pin() } else { name.to_owned() })
        .collect();
    let map = policy.as_object_mut().unwrap();
    map.retain(|key, value| {
        if value == true
            && !keys.contains(key)
            && npa(key, Path::new("."))
                .is_ok_and(|p| p.name.as_deref() == Some(name) && p.kind == Kind::Version)
        {
            changes.push(
                json!({"key":key,"change":if pin{"removed-stale"}else{"removed-pinned-allow"}}),
            );
            return false;
        }
        true
    });
    for key in &keys {
        if map.get(key) != Some(&Value::Bool(true)) {
            map.insert(key.clone(), true.into());
            changes.push(json!({"key":key,"change":"added"}));
        }
    }
    if pin && map.get(name) == Some(&Value::Bool(true)) {
        map.shift_remove(name);
        changes.push(json!({"key":name,"change":"replaced-by-pin"}));
    }
    changes
}
