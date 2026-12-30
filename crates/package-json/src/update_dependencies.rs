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
            // orderDeps uses localeCompare('en'). Object.keys enumerates
            // integer indices first even when inserted in a different order.
            items.sort_by(|(a, _), (b, _)| {
                crate::normalize::object_key_index(a)
                    .cmp(&crate::normalize::object_key_index(b))
                    .then_with(|| ENGLISH.compare(a, b))
            });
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
