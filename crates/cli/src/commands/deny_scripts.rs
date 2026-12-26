//! Denials apply to every version of a dependency.
use super::*;
pub(super) fn deny(policy: &mut Value, name: &str) -> Vec<Value> {
    let mut changes = Vec::new();
    let map = policy.as_object_mut().unwrap();
    map.retain(|key, _| {
        if key != name
            && npa(key, Path::new(".")).is_ok_and(|p| {
                p.name.as_deref() == Some(name)
                    && matches!(p.kind, Kind::Version | Kind::Range | Kind::Tag)
            })
        {
            changes.push(json!({"key":key,"change":"removed-pinned-allow"}));
            return false;
        }
        true
    });
    if map.get(name) != Some(&Value::Bool(false)) {
        map.insert(name.into(), false.into());
        changes.push(json!({"key":name,"change":"added"}));
    }
    changes
}
