//! npm/cli workspaces/libnpmexec/lib/strict-allow-scripts-preflight.js.
//! The caller supplies trusted graph facts separately from the package
//! manifest. Never infer policy identity or exemptions from package fields.
use modpkg_arborist::{Node, script_allowed::is_script_allowed};
use serde_json::Value;
use std::path::Path;

#[derive(Default)]
pub struct Policy {
    pub strict_allow_scripts: bool,
    pub ignore_scripts: bool,
    pub dangerously_allow_all_scripts: bool,
    pub allow_scripts: Value,
}

#[derive(Default)]
pub struct GraphFacts<'a> {
    pub resolved: Option<&'a str>,
    pub registry: Option<bool>,
    pub workspace: bool,
    pub bundled: bool,
    pub inert: bool,
    pub extraneous: bool,
    pub has_parent: bool,
    pub incoming_links: usize,
    /// A caller-verified extraction directory, when extraction has finished.
    pub extracted: Option<&'a Path>,
}

pub struct Candidate<'a> {
    pub node: &'a Node,
    pub facts: GraphFacts<'a>,
}
impl Candidate<'_> {
    fn unreviewed(&self, policy: &Value) -> Result<Option<String>, String> {
        let node = self.node;
        let facts = &self.facts;
        if node.location.is_empty()
            || node.target.is_some()
            || facts.workspace
            || facts.bundled
            || facts.inert
            || (facts.extraneous && !facts.has_parent && facts.incoming_links == 0)
        {
            return Ok(None);
        }
        if let Some(resolved) = facts.resolved
            && is_script_allowed(policy, resolved, facts.registry == Some(true)).is_some()
        {
            return Ok(None);
        }
        let pkg = &node.package;
        let script = |event: &str| pkg["scripts"][event].as_str().filter(|s| !s.is_empty());
        let mut install = script("install");
        if install.is_none()
            && script("preinstall").is_none()
            && pkg["gypfile"] != false
            && let Some(dir) = facts.extracted
            && dir
                .join("binding.gyp")
                .try_exists()
                .map_err(|e| e.to_string())?
        {
            install = Some("node-gyp rebuild");
        }
        let mut commands = Vec::new();
        for (event, cmd) in [
            ("preinstall", script("preinstall")),
            ("install", install),
            ("postinstall", script("postinstall")),
            (
                "prepare",
                if facts.registry == Some(false) {
                    script("prepare")
                } else {
                    None
                },
            ),
        ] {
            if let Some(cmd) = cmd {
                commands.push(format!("{event}: {cmd}"))
            }
        }
        if commands.is_empty() {
            return Ok(None);
        }
        let name = pkg["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or(&node.name);
        let version = node
            .version
            .as_ref()
            .filter(|v| !v.is_empty())
            .map(|v| format!("@{v}"))
            .unwrap_or_default();
        let line = format!("  {name}{version} ({})", commands.join("; "));
        Ok(Some(line.replace(char::is_control, " ")))
    }
}

/// A successful check means all relevant scripts have a policy decision.
/// Explicit denials still have to be enforced at execution time.
pub fn check<'a>(
    policy: &Policy,
    ideal: &mut Option<Vec<Candidate<'a>>>,
    build: impl FnOnce() -> Result<Vec<Candidate<'a>>, String>,
) -> Result<(), String> {
    if !policy.strict_allow_scripts || policy.ignore_scripts || policy.dangerously_allow_all_scripts
    {
        return Ok(());
    }
    if ideal.is_none() {
        *ideal = Some(build()?);
    }
    let mut lines = Vec::new();
    for candidate in ideal.iter().flatten() {
        if let Some(line) = candidate.unreviewed(&policy.allow_scripts)? {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    Err(format!(
        "ESTRICTALLOWSCRIPTS: --strict-allow-scripts: {} package(s) have install scripts not covered by allowScripts:\n{}\nPass --allow-scripts=<pkg> for one-off approval, or bypass this check with --dangerously-allow-all-scripts.",
        lines.len(),
        lines.join("\n")
    ))
}
