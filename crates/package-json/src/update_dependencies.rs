use serde_json::Value;
use std::sync::LazyLock;

static ENGLISH: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
    icu_collator::Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
        .expect("compiled English collation data")
});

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
        // One pass keeps the remaining insertion order without shifting
        // the tail of a large dependency map for each optional package.
        deps.retain(|name, _| !optional.contains_key(name));
    }
    for key in TYPES {
        if let Some(values) = changes[key].as_object() {
            let Some(deps) = next
                .get_mut(key)
                .and_then(Value::as_object_mut)
                .filter(|d| !d.is_empty() && !values.is_empty())
            else {
                if let Some(m) = next.as_object_mut() {
                    m.shift_remove(key);
                }
                continue;
            };
            // orderDeps uses localeCompare('en'). Object.keys enumerates
            // integer indices first even when inserted in a different order.
            let order = |a: &str, b: &str| {
                crate::normalize::object_key_index(a)
                    .cmp(&crate::normalize::object_key_index(b))
                    .then_with(|| ENGLISH.compare(a, b))
            };
            if deps.keys().is_sorted_by(|a, b| order(a, b).is_le()) {
                continue;
            }
            let mut items: Vec<_> = std::mem::take(deps).into_iter().collect();
            items.sort_by(|(a, _), (b, _)| order(a, b));
            deps.extend(items);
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

// npm/package-json v8.0.0 lib/update-dependencies.js removes optional
// duplicates before restoring peers that were also production dependencies.
#[test]
fn large_optional_sections_keep_peer_reinsertion_order() {
    use serde_json::json;

    let original = json!({"dependencies":{"d000":"orig"},"peerDependencies":{"d000":"old"}});
    for reverse in [false, true] {
        let mut changes = json!({
            "dependencies":{}, "optionalDependencies":{}, "peerDependencies":{"d000":"next"}
        });
        for i in 0..128 {
            let n = if reverse { 127 - i } else { i };
            let key = format!("d{n:03}");
            changes["dependencies"][&key] = json!("prod");
            if n % 2 == 0 {
                changes["optionalDependencies"][&key] = json!("opt");
            }
        }
        let mut pkg = crate::PackageJson::from_content(original.clone()).unwrap();
        pkg.update(&changes).unwrap();
        let deps = pkg.content["dependencies"].as_object().unwrap();
        let optional = pkg.content["optionalDependencies"].as_object().unwrap();
        assert_eq!(deps.len(), 65);
        assert_eq!(optional.len(), 64);
        assert_eq!(deps.keys().next().unwrap(), "d001");
        assert_eq!(deps.keys().next_back().unwrap(), "d000");
        assert_eq!(deps["d000"], "next");
        assert_eq!(optional["d000"], "opt");
        assert!(optional.keys().is_sorted());
        assert_eq!(changes["dependencies"]["d000"], "prod");
    }
}

// npm/package-json v8.0.0 test/update-dependencies.js "deps are alphabetized".
#[test]
fn dependency_order_uses_english_collation_for_each_updated_section() {
    use serde_json::json;

    let deps = json!({
        "z":"1","a.b":"1","a-b":"1","a_b":"1","A":"1","a":"1",
        "@s/z":"1","å":"1","á":"1","10":"1","2":"1"
    });
    let expected = "2 10 @s/z a A á å a_b a-b a.b z";
    for section in TYPES {
        let mut pkg = crate::PackageJson::from_content(json!({})).unwrap();
        pkg.update(&json!({(section):deps})).unwrap();
        let values = pkg.content[section].as_object().unwrap();
        let keys: Vec<_> = values.keys().map(String::as_str).collect();
        assert_eq!(keys.join(" "), expected, "{section}");
    }
}
