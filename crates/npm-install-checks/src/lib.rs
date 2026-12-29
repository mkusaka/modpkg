//! Native port of npm-install-checks/lib/index.js. See LICENSE.
mod dev_engines;
pub use dev_engines::{DevEngineIssue, check_dev_engines};
pub mod current_env;
pub use current_env::Environment;
use modpkg_node_semver::{Options, Range, SemVer};
use serde_json::Value;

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
            let value = match &self.required[key] {
                Value::String(s) => s.clone(),
                Value::Array(items) if !items.is_empty() => items
                    .iter()
                    .map(|v| v.as_str().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(","),
                _ => continue,
            };
            expected.insert(key.to_string(), Value::String(value.clone()));
            if let Some(v) = current {
                actual.insert(key.to_string(), Value::String(v.to_owned()));
            }
            fields.push((key, value, current.unwrap_or("undefined")));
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

fn required(value: &Value) -> bool {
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
    let opts = Options {
        include_prerelease: true,
        ..Options::default()
    };
    for (name, version) in [("node", node.filter(|_| !force)), ("npm", npm)] {
        let Some(version) = version.filter(|v| !v.is_empty()) else {
            continue;
        };
        let range = &pkg["engines"][name];
        if !required(range) {
            continue;
        }
        if !range
            .as_str()
            .and_then(|s| Range::parse_with(s, opts).ok())
            .is_some_and(|r| SemVer::parse_with(version, opts).is_ok_and(|v| r.test(&v)))
        {
            return Err(Error {
                required: Box::new(pkg["engines"].clone()),
                code: "EBADENGINE",
                message: "Unsupported engine",
            });
        }
    }
    Ok(())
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
        if required(&pkg[name]) && !current.is_some_and(|v| check_list(v, &pkg[name])) {
            return Err(Error {
                required: Box::new(
                    serde_json::json!({"os":pkg["os"],"cpu":pkg["cpu"],"libc":pkg["libc"]}),
                ),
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
