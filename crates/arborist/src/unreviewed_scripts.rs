//! Shared, read-only script review over Arborist inventory snapshots.
//! Pass graph node records, not untrusted package manifests. In particular
//! isRegistryDependency and linksIn come from the graph.
use crate::{install_scripts::get_install_scripts, script_allowed::PolicySource, Error};
use serde_json::{Map, Value};

#[derive(Default)]
pub struct Options {
    pub ignore_scripts: bool,
    pub allow_all_scripts: bool,
    pub include_when_ignored: bool,
    pub skip_extraneous: bool,
}

#[derive(Debug)]
pub struct Pending<'a> {
    pub node: &'a Value,
    pub scripts: Map<String, Value>,
}

pub fn collect<'a>(
    inventory: Option<&'a [Value]>,
    policy: &Value,
    options: Options,
) -> Vec<Pending<'a>> {
    collect_with(inventory, policy, options, |node| {
        get_install_scripts(
            &node["package"],
            node["resolved"].as_str(),
            node["isRegistryDependency"].as_bool(),
            node["hasInstallScript"] == true,
            None,
        )
    })
}

/// The caller can supply a filesystem-aware detector for trusted locations.
pub fn collect_with<'a>(
    inventory: Option<&'a [Value]>,
    policy: &Value,
    options: Options,
    mut detect: impl FnMut(&Value) -> Map<String, Value>,
) -> Vec<Pending<'a>> {
    if options.allow_all_scripts || (options.ignore_scripts && !options.include_when_ignored) {
        return vec![];
    }
    let mut pending = Vec::new();
    for node in inventory.unwrap_or_default() {
        if [
            "isProjectRoot",
            "isWorkspace",
            "isLink",
            "inBundle",
            "inert",
        ]
        .iter()
        .any(|field| node[*field] == true)
        {
            continue;
        }
        if options.skip_extraneous
            && node["extraneous"] == true
            && node["parent"].is_null()
            && node["linksIn"].as_array().is_some_and(Vec::is_empty)
        {
            continue;
        }
        if PolicySource::from_node(node).decision(policy).is_some() {
            continue;
        }
        let scripts = detect(node);
        if !scripts.is_empty() {
            pending.push(Pending { node, scripts });
        }
    }
    pending
}

/// The full report includes lifecycle command text. CLI callers decide
/// whether a redacted summary is necessary for their output destination.
pub fn strict_error(pending: &[Pending<'_>], remediation: Option<&str>) -> Error {
    let mut message = format!(
        "--strict-allow-scripts: {} package(s) have install scripts not covered by allowScripts:\n",
        pending.len()
    );
    for entry in pending {
        let pkg = &entry.node["package"];
        let name = pkg["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .or_else(|| entry.node["name"].as_str())
            .unwrap_or_default();
        let mut label = name.to_owned();
        if let Some(version) = pkg["version"].as_str().filter(|v| !v.is_empty()) {
            label.push('@');
            label.push_str(version);
        }
        let events = entry
            .scripts
            .iter()
            .map(|(event, body)| format!("{event}: {}", body.as_str().unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("; ");
        message.push_str(&format!("  {label} ({events})\n"));
    }
    message.push_str(remediation.unwrap_or("undefined"));
    Error::new("ESTRICTALLOWSCRIPTS", message)
}
