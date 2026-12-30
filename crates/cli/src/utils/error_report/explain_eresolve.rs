//! Dependency conflict rendering from npm/cli lib/utils/explain-eresolve.js
//! and explain-dep.js (ISC). Input is a structured Arborist explanation,
//! not a raw error dump. Only display fields are read.
use serde_json::Value;
use std::collections::HashSet;

fn field<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key].as_str().unwrap_or_default()
}

fn style(value: &str, kind: &str, color: bool) -> String {
    if !color || value.is_empty() {
        return value.to_owned();
    }
    let (open, close) = match kind {
        "extraneous" => ("31", "39"),
        "dev" => ("34", "39"),
        "optional" => ("35", "39"),
        "peer" => ("95", "39"),
        "workspace" => ("94", "39"),
        "overridden" => ("2", "22"),
        "path" => ("1", "22"),
        "bundled" => ("4m\x1b[36", "39m\x1b[24"),
        _ => return value.to_owned(),
    };
    format!("\x1b[{open}m{value}\x1b[{close}m")
}

fn node_id(node: &Value) -> String {
    use std::borrow::Cow;

    // npm interpolates these fields directly. Only explainFrom substitutes
    // "the root project" when rendering a dependency's origin.
    let part = |key: &str| match node.get(key) {
        None => Cow::Borrowed("undefined"),
        Some(Value::Null) => Cow::Borrowed("null"),
        Some(value) => modpkg_package_json::field_label(value).unwrap_or_default(),
    };
    format!("{}@{}", part("name"), part("version"))
}

fn print_node(node: &Value, color: bool) -> String {
    let mut out = node_id(node);
    if node["isWorkspace"] == true {
        out = style(&out, "workspace", color);
    }
    for key in [
        "extraneous",
        "dev",
        "optional",
        "peer",
        "bundled",
        "overridden",
    ] {
        if node[key] == true {
            out.push(' ');
            out.push_str(&style(key, key, color));
        }
    }
    let location = field(node, "location");
    if !location.is_empty() {
        // Chalk closes and reopens dim across the line break.
        if color {
            out.push_str("\x1b[2m\x1b[22m\n\x1b[2m");
            out.push_str(location);
            out.push_str("\x1b[22m");
        } else {
            out.push('\n');
            out.push_str(location);
        }
    }
    out
}

fn overflow(edges: &[Value]) -> String {
    let mut names = Vec::new();
    let mut length = 0;
    for (i, edge) in edges.iter().enumerate() {
        let name = edge["from"]["name"].as_str().unwrap_or("the root project");
        length += name.encode_utf16().count();
        if length >= 50 && i + 1 < edges.len() {
            names.push("...");
            break;
        }
        names.push(name);
    }
    format!("{} more ({})", edges.len(), names.join(", "))
}

struct Renderer {
    color: bool,
    active: HashSet<String>,
    full: bool,
}

impl Renderer {
    fn node(&mut self, value: &Value, depth: usize) -> String {
        let mut out = print_node(value, self.color);
        if depth == 0 {
            return out;
        }
        let mut lines = Vec::new();
        if let Some(edges) = value["dependents"].as_array() {
            let max = if self.full {
                edges.len()
            } else {
                depth.div_ceil(2).min(edges.len())
            };
            for edge in &edges[..max] {
                lines.push(self.edge(edge, depth));
            }
            if max < edges.len() {
                lines.push(overflow(&edges[max..]));
            }
        }
        if let Some(links) = value["linksIn"].as_array() {
            for link in links {
                lines.push(self.node(link, depth - 1));
            }
        }
        for line in lines {
            out.push_str("\n  ");
            out.push_str(&line.replace('\n', "\n  "));
        }
        out
    }

    fn origin(&mut self, node: &Value, depth: usize) -> String {
        // explainFrom tests truthiness before interpolating either field.
        fn truthy(v: &Value) -> bool {
            !v.is_null() && v != false && v.as_f64() != Some(0.0) && v != ""
        }
        if !truthy(&node["name"]) && !truthy(&node["version"]) {
            return "the root project".into();
        }
        let id = format!("{}:{}", node_id(node), field(node, "location"));
        if !self.active.insert(id.clone()) {
            return print_node(node, self.color);
        }
        let text = self.node(node, depth.saturating_sub(1));
        self.active.remove(&id);
        text
    }

    fn edge(&mut self, value: &Value, depth: usize) -> String {
        let kind = field(value, "type");
        let mut parts = Vec::new();
        if kind != "prod" && !kind.is_empty() {
            parts.push(style(kind, kind, self.color));
        }
        if value["bundled"] == true {
            parts.push(style("bundled", "bundled", self.color));
        }
        let name = field(value, "name");
        let spec = field(value, "spec");
        let mut dep = if kind == "workspace" {
            let target = std::path::Path::new(spec.strip_prefix("file:").unwrap_or(spec));
            let root = std::path::Path::new(field(&value["from"], "location"));
            let path = modpkg_npm_package_arg::node_relative(root, target)
                .unwrap_or_else(|_| target.to_owned());
            style(&path.to_string_lossy(), "path", self.color)
        } else {
            format!("{name}@\"{spec}\"")
        };
        if value["overridden"] == true {
            parts.push(style("overridden", "overridden", self.color));
            dep.push_str(&format!(" (was \"{}\")", field(value, "rawSpec")));
        }
        parts.push(dep);
        parts.push("from".into());
        parts.push(self.origin(&value["from"], depth));
        let mut message = parts.join(" ");
        let repair = &value["packageExtensions"];
        if repair.is_object() {
            let selector = field(repair, "selector");
            let section = field(repair, "field");
            let label = format!(" (added by packageExtensions[\"{selector}\"].{section}.{name})");
            message.push_str(&style(&label, "overridden", self.color));
        }
        let extension = &value["npmExtension"];
        if extension.is_object() {
            let point = field(extension, "extensionPoint");
            let section = field(extension, "field");
            let label = format!(" (changed by .npm-extension {point} {section}.{name})");
            message.push_str(&style(&label, "overridden", self.color));
        }
        message
    }
}

/// Render a standalone dependency. At depth zero this is npm's printNode,
/// with neither dependents nor incoming links expanded.
pub fn explain_node(node: &Value, color: bool, depth: usize) -> String {
    let mut renderer = Renderer {
        color,
        active: HashSet::new(),
        full: depth == usize::MAX,
    };
    let rendered = renderer.node(node, depth.min(128));
    crate::error_message::terminal_lines(&rendered).into_owned()
}

/// Limit recursion independently of the maximum number of edges displayed.
pub fn explain(error: &Value, color: bool, depth: usize) -> String {
    let mut renderer = Renderer {
        color,
        active: HashSet::new(),
        full: depth == usize::MAX,
    };
    let edge = &error["edge"];
    let current = &error["current"];
    let peer = &error["peerConflict"];
    let mut lines = Vec::new();
    let depth = depth.min(128);
    if let Some(root) = [&error["dep"], current, &edge["from"]]
        .into_iter()
        .map(|n| &n["whileInstalling"])
        .find(|v| v.is_object())
    {
        lines.push(format!("While resolving: {}", print_node(root, color)));
    }
    let found = if current.is_object() {
        renderer.node(current, depth)
    } else if peer["current"].is_object() {
        renderer.node(&peer["current"], depth)
    } else if error["currentEdge"].is_object() {
        renderer.edge(&error["currentEdge"], depth)
    } else {
        renderer.edge(edge, depth)
    };
    lines.push(format!("Found: {found}"));
    lines.push(format!(
        "\nCould not resolve dependency:\n{}",
        renderer.edge(edge, depth)
    ));
    if peer.is_object() {
        lines.push(format!(
            "\nConflicting peer dependency: {}",
            renderer.node(&peer["peer"], depth)
        ));
    }
    crate::error_message::terminal(&lines.join("\n")).into_owned()
}

/// Direct callback for Context::report. Keep the text file independent of
/// the terminal's color settings.
pub fn report(error: &Value, color: bool, file_color: bool) -> (String, String) {
    let flags = if error["strictPeerDeps"] == true {
        "--no-strict-peer-deps, --force, or --legacy-peer-deps"
    } else {
        "--force or --legacy-peer-deps"
    };
    let fix = format!(
        "Fix the upstream dependency conflict, or retry this command with {flags} to accept an incorrect (and potentially broken) dependency resolution."
    );
    let summary = explain(error, color, 4);
    let full = explain(error, file_color, usize::MAX);
    (
        format!("{summary}\n\n{fix}"),
        format!("# npm resolution error report\n\n{full}\n\n{fix}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/cli 7acc3775 test/lib/utils/explain-dep.js:334, extended to
    // exercise explainFrom with non-string versions and no name.
    #[test]
    fn unnamed_edge_origin_uses_raw_version_truthiness() {
        let mut renderer = Renderer {
            color: false,
            active: HashSet::new(),
            full: false,
        };
        for (version, expected) in [
            (serde_json::json!(0), "the root project"),
            (serde_json::json!(42), "undefined@42"),
            (serde_json::json!([]), "undefined@"),
        ] {
            let from = serde_json::json!({ "version": version });
            assert_eq!(renderer.origin(&from, 2), expected);
            assert!(renderer.active.is_empty());
        }
    }

    // npm/cli test/lib/utils/explain-dep.js:334.
    #[test]
    fn standalone_edge_with_empty_history() {
        let edge = serde_json::json!({
            "type": "prod", "name": "some-dep", "spec": "1.x",
            "from": {
                "name": "parent-pkg", "version": "2.0.0",
                "location": "node_modules/parent-pkg", "dependents": [],
            }
        });
        let mut renderer = Renderer {
            color: false,
            active: HashSet::new(),
            full: false,
        };
        assert_eq!(
            renderer.edge(&edge, 2),
            r#"some-dep@"1.x" from parent-pkg@2.0.0
node_modules/parent-pkg"#
        );
        assert!(renderer.active.is_empty());
    }
}
