//! Port of npm/cli workspaces/libnpmfund/lib/index.js.
use modpkg_arborist::{Node, Tree};
use modpkg_package_json::{PackageJson, field_label};
use serde_json::{Map, Value, json};
use std::{borrow::Cow, collections::HashSet};
use url::Url;

pub fn normalize_funding(funding: &Value) -> Value {
    let normalize = |item: &Value| match item {
        Value::String(s) => json!({"url":s}),
        item => item.clone(),
    };
    match funding {
        // [].concat(funding || []) drops a falsy scalar before mapping.
        // Its missing first item is represented as JSON null here.
        Value::Bool(false) => Value::Null,
        Value::String(s) if s.is_empty() => Value::Null,
        Value::Number(n) if n.as_f64() == Some(0.0) => Value::Null,
        Value::Array(items) => Value::Array(items.iter().map(normalize).collect()),
        value => normalize(value),
    }
}

pub fn is_valid_funding(value: &Value) -> bool {
    if let Some(sources) = value.as_array() {
        return sources.iter().all(|v| !v.is_array() && is_valid_funding(v));
    }
    value
        .as_str()
        .or_else(|| value["url"].as_str())
        .is_some_and(|raw| {
            !raw.chars().any(char::is_control)
                && Url::parse(raw).is_ok_and(|url| {
                    matches!(url.scheme(), "https" | "http")
                        && url.has_host()
                        && url.username().is_empty()
                        && url.password().is_none()
                })
        })
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

// readTree copies the original truthy value. Only tracked() needs
// String(version), so a numeric version stays numeric in JSON output.
fn attach_version(record: &mut Value, package: &Value) {
    let version = &package["version"];
    if truthy(version) {
        record["version"] = version.clone();
    }
}

#[derive(Default)]
struct Visit<'a> {
    seen: HashSet<String>,
    count: usize,
    count_only: bool,
    selected: Option<&'a HashSet<&'a str>>,
}
impl<'a> Visit<'a> {
    fn dependencies(
        &mut self,
        tree: &'a Tree,
        parent: &'a Node,
        depth: usize,
    ) -> Result<Map<String, Value>, String> {
        if depth > 128 {
            return Err("EFUNDDEPTH: funding tree too deep".into());
        }
        let mut direct = vec![];
        for edge in parent.edges_out.values() {
            let Some(node) = edge.to.as_deref().and_then(|loc| tree.inventory.get(loc)) else {
                continue;
            };
            let node = node
                .target
                .as_deref()
                .and_then(|target| tree.inventory.get(target))
                .unwrap_or(node);
            if !node.package.is_object()
                || self
                    .selected
                    .is_some_and(|set| !set.contains(node.location.as_str()))
            {
                continue;
            }
            // Unlike the root fallback, both tracked() and the output
            // key use the declared name, not the installation slot.
            let name = match node.manifest_name_value() {
                None => Cow::Borrowed("undefined"),
                Some(Value::Null) => Cow::Borrowed("null"),
                Some(value) => field_label(value)?,
            };
            let version = PackageJson::version_key(&node.package)?;
            // tracked() concatenates without a delimiter, so lib2@3.0.0
            // and lib@23.0.0 share the first entry in traversal order.
            let mut key = String::with_capacity(name.len() + version.len());
            key.push_str(&name);
            key.push_str(&version);
            if self.seen.insert(key) {
                direct.push((node, name));
            }
        }
        let mut result = Map::new();
        let mut trailing = Map::new();
        for (node, name) in direct {
            // getFundingDependencies checks edgesOut.size before
            // recursing. A leaf needs no child map or extra depth.
            let children = if node.edges_out.is_empty() {
                None
            } else {
                let deps = self.dependencies(tree, node, depth + 1)?;
                (!deps.is_empty()).then_some(deps)
            };
            let funding = &node.package["funding"];
            if is_valid_funding(funding) {
                self.count += 1;
                // countOnly still visits descendants and deduplicates
                // shared packages, but never clones funding records.
                if self.count_only {
                    continue;
                }
                let mut item = json!({});
                attach_version(&mut item, &node.package);
                item["funding"] = normalize_funding(funding);
                if let Some(deps) = children {
                    item["dependencies"] = Value::Object(deps);
                }
                result.insert(name.into_owned(), item);
            } else if let Some(deps) = children {
                trailing.extend(deps);
            }
        }
        result.extend(trailing);
        // Object.assign keeps insertion order for ordinary keys, but
        // index keys enumerate first, including promoted descendants.
        // Sort only after tracking and merging so traversal is unchanged.
        let index = |name: &str| {
            if name.starts_with('+') || name.len() > 1 && name.starts_with('0') {
                u32::MAX
            } else {
                name.parse::<u32>().unwrap_or(u32::MAX)
            }
        };
        if !result.keys().map(|name| index(name)).is_sorted() {
            let mut items: Vec<_> = result.into_iter().collect();
            items.sort_by_key(|(name, _)| index(name));
            result = items.into_iter().collect();
        }
        Ok(result)
    }
}
pub fn read_tree(tree: &Tree) -> Result<Value, String> {
    read_tree_with_options(tree, None, false, None)
}

pub fn read_tree_with_options(
    tree: &Tree,
    path: Option<&str>,
    count_only: bool,
    selected: Option<&HashSet<&str>>,
) -> Result<Value, String> {
    let root = tree.root().ok_or("missing funding root")?;
    let mut visit = Visit {
        count_only,
        // npm applies its workspace dependency filter only when nonempty.
        selected: selected.filter(|set| !set.is_empty()),
        ..Default::default()
    };
    let deps = visit.dependencies(tree, root, 0)?;
    if count_only {
        return Ok(json!({"length":visit.count}));
    }
    let mut result = json!({"length":visit.count});
    result["name"] = match root.manifest_name_value() {
        Some(name) if truthy(name) => name.clone(),
        _ if !root.name.is_empty() => Value::from(root.name.as_str()),
        _ => path.map_or(Value::Null, Value::from),
    };
    attach_version(&mut result, &root.package);
    if is_valid_funding(&root.package["funding"]) {
        result["funding"] = normalize_funding(&root.package["funding"]);
    }
    result["dependencies"] = Value::Object(deps);
    Ok(result)
}

// npm/cli 7acc3775 workspaces/libnpmfund/test/index.js "multi-level
// nested items tree" and "countOnly option", at the native depth limit.
#[test]
fn a_funded_leaf_needs_no_additional_recursion_level() {
    use modpkg_arborist::{Arborist, Shrinkwrap};

    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","dependencies":{"leaf":"*"}},
        "node_modules/leaf":{
            "name":"leaf","version":"1.0.0","funding":"https://example.com"
        }
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let root = tree.root().unwrap();
    for count_only in [true, false] {
        let mut visit = Visit {
            count_only,
            ..Default::default()
        };
        let deps = visit.dependencies(&tree, root, 128).unwrap();
        assert_eq!(visit.count, 1);
        assert_eq!(deps.is_empty(), count_only);
        if !count_only {
            assert_eq!(deps["leaf"]["funding"]["url"], "https://example.com");
            assert!(deps["leaf"].get("dependencies").is_none());
        }
        let error = visit.dependencies(&tree, root, 129).unwrap_err();
        assert!(error.starts_with("EFUNDDEPTH:"));
    }
}

/// Load the actual project tree, including links, before gathering funding data.
pub fn read(path: &std::path::Path, count_only: bool) -> Result<Value, String> {
    let tree = modpkg_arborist::Arborist::new(path)
        .load_actual()
        .map_err(|e| e.to_string())?;
    read_tree_with_options(&tree, path.to_str(), count_only, None)
}
