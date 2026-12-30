//! Port of npm/cli workspaces/libnpmfund/lib/index.js.
use modpkg_arborist::{Node, Tree};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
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

#[derive(Default)]
struct Visit<'a> {
    seen: HashSet<(&'a str, Option<&'a str>)>,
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
            if self
                .seen
                .insert((node.package_name(), node.version.as_deref()))
            {
                direct.push(node);
            }
        }
        let mut result = Map::new();
        let mut trailing = Map::new();
        for node in direct {
            let children = self.dependencies(tree, node, depth + 1)?;
            let funding = &node.package["funding"];
            if is_valid_funding(funding) {
                self.count += 1;
                // countOnly still visits descendants and deduplicates
                // shared packages, but never clones funding records.
                if self.count_only {
                    continue;
                }
                let mut item = json!({});
                if let Some(v) = node.version.as_deref().filter(|s| !s.is_empty()) {
                    item["version"] = v.into();
                }
                item["funding"] = normalize_funding(funding);
                if !children.is_empty() {
                    item["dependencies"] = Value::Object(children);
                }
                result.insert(node.package_name().into(), item);
            } else {
                trailing.extend(children);
            }
        }
        result.extend(trailing);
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
    let name = root.package["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| (!root.name.is_empty()).then_some(root.name.as_str()))
        .or(path);
    let mut result = json!({"length":visit.count,"name":name});
    if let Some(version) = root.version.as_deref().filter(|s| !s.is_empty()) {
        result["version"] = version.into();
    }
    if is_valid_funding(&root.package["funding"]) {
        result["funding"] = normalize_funding(&root.package["funding"]);
    }
    result["dependencies"] = Value::Object(deps);
    Ok(result)
}

/// Load the actual project tree, including links, before gathering funding data.
pub fn read(path: &std::path::Path, count_only: bool) -> Result<Value, String> {
    let tree = modpkg_arborist::Arborist::new(path)
        .load_actual()
        .map_err(|e| e.to_string())?;
    read_tree_with_options(&tree, path.to_str(), count_only, None)
}
