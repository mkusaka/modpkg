//! Human-readable install output, following npm/cli lib/utils/reify-output.js.
#[path = "reify_output/diff.rs"]
pub mod diff;
#[path = "reify_output/workspace.rs"]
pub mod workspace;
use serde_json::Value;

pub fn summary(
    added: usize,
    removed: usize,
    changed: usize,
    audited: usize,
    millis: u128,
) -> String {
    let mut parts: Vec<_> = [
        ("added", added),
        ("removed", removed),
        ("changed", changed),
        ("audited", audited),
    ]
    .into_iter()
    .filter(|(_, n)| *n != 0)
    .map(|(verb, n)| format!("{verb} {n} package{}", if n == 1 { "" } else { "s" }))
    .collect();
    if added == 0 && removed == 0 && changed == 0 {
        parts.insert(0, "up to date".into());
    } else if parts.len() > 1 {
        parts.last_mut().unwrap().insert_str(0, "and ");
    }
    let (scale, suffix) = [(86400000, "d"), (3600000, "h"), (60000, "m"), (1000, "s")]
        .into_iter()
        .find(|(unit, _)| millis >= *unit)
        .unwrap_or((1, "ms"));
    format!(
        "\n{} in {}{suffix}",
        parts.join(", "),
        (millis + scale / 2) / scale
    )
}

pub fn funding(count: u64, global: bool) -> Option<String> {
    if global || count == 0 {
        return None;
    }
    let plural = if count == 1 {
        "package is"
    } else {
        "packages are"
    };
    Some(format!(
        "\n{count} {plural} looking for funding\n  run `mod fund` for details"
    ))
}

pub fn warning(entries: &[Value], global: bool) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let count = entries.len();
    let label = if count == 1 { "package" } else { "packages" };
    let mut lines = vec![format!(
        "{count} {label} had install scripts blocked because they are not covered by allowScripts:"
    )];
    let mut names = Vec::new();
    for entry in entries {
        let name = entry["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("<unknown>");
        names.push(name);
        let version = entry["version"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|v| format!("@{v}"))
            .unwrap_or_default();
        let events = entry["scripts"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(event, cmd)| Some(format!("{event}: {}", cmd.as_str()?)))
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("  {name}{version} ({events})"));
    }
    lines.push(String::new());
    lines.push(if global {
        let list = names.join(",");
        format!("Run `mod install -g --allow-scripts={list}` to allow these scripts once, or `mod config set allow-scripts={list} --location=user` to allow them for all global installs.")
    } else {
        "Run `mod install-scripts ls` to review, or `mod install-scripts approve <pkg>` to allow.".into()
    });
    Some(lines.join("\nmod warn install-scripts "))
}

pub fn include_scripts(report: &mut Value, entries: &[Value], root: &std::path::Path) {
    if entries.is_empty() {
        return;
    }
    let mut scripts = entries.to_vec();
    for item in &mut scripts {
        if let Some(path) = item["path"].as_str() {
            item["path"] = serde_json::json!(root.join(path));
        }
    }
    report["unreviewedScripts"] = scripts.into();
}

/// Keep the traversal order used by npm's depth-first diff visitor.
pub fn json_summary(
    mut add: Vec<Value>,
    mut remove: Vec<Value>,
    mut change: Vec<Value>,
    audited: usize,
    funding: u64,
    audit: Option<Value>,
) -> Value {
    add.reverse();
    remove.reverse();
    change.reverse();
    let mut report = serde_json::json!({"add":add,"added":add.len(),"audited":audited,"change":change,"changed":change.len(),"funding":funding,"remove":remove,"removed":remove.len()});
    if let Some(metadata) = audit {
        report["audit"] = metadata;
    }
    report
}

pub fn vulnerability_count(audit: &Value) -> Option<String> {
    let metadata = audit.get("metadata").unwrap_or(audit);
    let count = metadata["vulnerabilities"]["total"].as_u64()?;
    let mut message = format!(
        "\nfound {count} vulnerabilit{}",
        if count == 1 { "y" } else { "ies" }
    );
    if count > 0 {
        message.push_str("\n\nRun `mod audit` for details.");
    }
    Some(message)
}
