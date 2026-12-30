//! Native port of npm-install-checks/lib/index.js. See LICENSE.
mod dev_engines;
pub use dev_engines::{DevEngineIssue, check_dev_engines};
pub mod current_env;
pub use current_env::Environment;
use modpkg_node_semver::{Options, satisfies_with};
use serde_json::{Value, json};

#[derive(Debug, PartialEq, Eq)]
pub struct Error {
    pub required: Box<Value>,
    pub code: &'static str,
    pub message: &'static str,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for Error {}

/// npm/cli lib/utils/error-message.js uses the running npm and Node
/// versions even when checking a prospective global npm upgrade.
pub fn engine_detail(id: &str, required: &str, node: &str, npm: &str) -> (String, String) {
    let reason = format!("Not compatible with your version of node/npm: {id}");
    let actual = json!({"node":node, "npm":npm});
    let info = format!("{reason}\nRequired: {required}\nActual:   {actual}");
    (reason, info)
}

impl Error {
    /// Match the normalized package id in npm-install-checks. Node's
    /// process.version has a leading v even if the resolver stripped it.
    pub fn engine_message(&self, name: &str, version: &str, node: &str, npm: &str) -> String {
        let id = if name.is_empty()
            || version.is_empty()
            || name.chars().chain(version.chars()).any(char::is_control)
        {
            "undefined".to_owned()
        } else {
            format!("{name}@{version}")
        };
        let runtime = format!("v{}", node.strip_prefix('v').unwrap_or(node));
        let (_, detail) = engine_detail(&id, &self.required.to_string(), &runtime, npm);
        format!("{}\n{detail}", self.message)
    }
}

// npm-install-checks 510a6fff lib/index.js uses fallback values for empty
// overrides. None already represents an undetected libc on a supplied host.
fn platform_defaults(mut env: Environment<'_>) -> Environment<'_> {
    if env.os.is_empty() {
        env.os = Environment::current().os;
    }
    if env.cpu.is_empty() {
        env.cpu = Environment::current().cpu;
    }
    if env.libc == Some("") {
        env.libc = if env.os == "linux" {
            Environment::current().libc
        } else {
            None
        };
    }
    env
}

impl Error {
    /// Format npm's platform rejection using only the fields this package
    /// actually requires. Nonempty allow/deny lists retain declaration order.
    pub fn platform_message(&self, pkgid: &str, environment: Environment<'_>) -> String {
        let environment = platform_defaults(environment);
        let mut expected = serde_json::Map::new();
        let mut actual = serde_json::Map::new();
        let mut fields = Vec::new();
        for (key, current) in [
            ("os", Some(environment.os)),
            ("cpu", Some(environment.cpu)),
            ("libc", environment.libc),
        ] {
            let Some(field) = self.required.get(key) else {
                continue;
            };
            let value = match field {
                Value::Array(items) if items.is_empty() => continue,
                Value::Array(items) => Value::String(
                    items
                        .iter()
                        .map(|v| v.as_str().unwrap_or_default())
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                _ => field.clone(),
            };
            let detail = match &value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            expected.insert(key.to_string(), value);
            // current-env.js returns null for failed Linux detection
            // and undefined on other hosts. Only null survives %j.
            let display = if let Some(v) = current {
                actual.insert(key.to_string(), Value::String(v.to_owned()));
                v
            } else if environment.os == "linux" {
                actual.insert(key.to_string(), Value::Null);
                "null"
            } else {
                "undefined"
            };
            fields.push((key, detail, display));
        }
        let longest = fields
            .iter()
            .map(|(key, _, _)| key.len())
            .max()
            .unwrap_or_default();
        let mut text = format!(
            "Unsupported platform for {pkgid}: wanted {} (current: {})",
            Value::Object(expected),
            Value::Object(actual)
        );
        for (key, required, value) in fields {
            let pad = " ".repeat(1 + longest - key.len());
            text.push_str(&format!(
                "\nValid {key}: {pad}{required}\nActual {key}:{pad}{value}"
            ));
        }
        text
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub fn check_engine(
    pkg: &Value,
    npm: Option<&str>,
    node: Option<&str>,
    force: bool,
) -> Result<(), Error> {
    if engine_compatible(pkg, npm, node, force) {
        return Ok(());
    }
    Err(Error {
        required: Box::new(pkg["engines"].clone()),
        code: "EBADENGINE",
        message: "Unsupported engine",
    })
}

/// Evaluate the same constraints for callers such as npm-pick-manifest
/// that only rank candidates and never consume the error payload.
pub fn engine_compatible(pkg: &Value, npm: Option<&str>, node: Option<&str>, force: bool) -> bool {
    let Some(engines) = pkg.get("engines") else {
        return true;
    };
    let opts = Options {
        include_prerelease: true,
        ..Options::default()
    };
    for (name, version) in [("node", node.filter(|_| !force)), ("npm", npm)] {
        let Some(version) = version.filter(|v| !v.is_empty()) else {
            continue;
        };
        let range = &engines[name];
        if !truthy(range) {
            continue;
        }
        // Manifest ranking checks each candidate's engines. Reuse cached
        // comparator groups without constructing a Range per candidate.
        if !range
            .as_str()
            .is_some_and(|s| satisfies_with(version, s, opts))
        {
            return false;
        }
    }
    true
}

pub fn check_platform(pkg: &Value, force: bool, env: Environment<'_>) -> Result<(), Error> {
    if force {
        return Ok(());
    }
    let env = platform_defaults(env);
    for (name, current) in [
        ("os", Some(env.os)),
        ("cpu", Some(env.cpu)),
        ("libc", env.libc),
    ] {
        if truthy(&pkg[name]) && !current.is_some_and(|v| check_list(v, &pkg[name])) {
            // Undefined requirements disappear from JSON. An explicit
            // null still belongs to the diagnostic when another rule fails.
            let mut required = serde_json::Map::new();
            for key in ["os", "cpu", "libc"] {
                if let Some(value) = pkg.get(key) {
                    required.insert(key.to_owned(), value.clone());
                }
            }
            return Err(Error {
                required: Box::new(Value::Object(required)),
                code: "EBADPLATFORM",
                message: "Unsupported platform",
            });
        }
    }
    Ok(())
}

fn check_list(value: &str, list: &Value) -> bool {
    let entries = list
        .as_array()
        .map_or(std::slice::from_ref(list), Vec::as_slice);
    if entries.len() == 1 && entries[0] == "any" {
        return true;
    }
    let mut negated = 0;
    let mut matched = false;
    for entry in entries {
        let Some(item) = entry.as_str() else {
            return false;
        };
        if let Some(excluded) = item.strip_prefix('!') {
            if excluded == value {
                return false;
            }
            negated += 1;
        } else {
            matched |= item == value;
        }
    }
    matched || negated == entries.len()
}
