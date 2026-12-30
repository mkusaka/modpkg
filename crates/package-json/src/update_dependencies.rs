use serde_json::Value;

pub(super) const TYPES: [&str; 4] = [
    "dependencies",
    "optionalDependencies",
    "devDependencies",
    "peerDependencies",
];

pub fn update_dependencies(next: &mut Value, original: &Value, changes: &Value) {
    if crate::normalize::present(&changes["dependencies"])
        && let Some(optional) = changes["optionalDependencies"].as_object()
        && let Some(deps) = next.get_mut("dependencies").and_then(Value::as_object_mut)
    {
        for key in optional.keys() {
            deps.shift_remove(key);
        }
    }
    for key in TYPES {
        if let Some(values) = changes[key].as_object() {
            if values.is_empty() {
                if let Some(m) = next.as_object_mut() {
                    m.shift_remove(key);
                }
                continue;
            }
            let mut items: Vec<_> = next[key]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            items.sort_by_cached_key(|(k, _)| k.to_lowercase());
            if items.is_empty() {
                if let Some(m) = next.as_object_mut() {
                    m.shift_remove(key);
                }
            } else {
                next[key] = Value::Object(items.into_iter().collect());
            }
        }
    }
    if let Some(peers) = original["peerDependencies"].as_object() {
        for name in peers.keys() {
            if original["dependencies"].get(name).is_some()
                && (next["dependencies"].is_null() || next["dependencies"].is_object())
                && let Some(new) = next["peerDependencies"].get(name).cloned()
            {
                next["dependencies"][name] = new;
            }
        }
    }
}
