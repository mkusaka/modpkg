//! Port of lib/dev-engines.js. Invalid configuration and unmet requirements
//! are reported separately, as in the upstream API.
use modpkg_node_semver::{Options, Range, SemVer};
use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub struct DevEngineIssue {
    pub engine: String,
    pub errors: Vec<String>,
    pub is_warn: bool,
    pub is_error: bool,
    pub current: Value,
    pub required: Value,
}

impl std::fmt::Display for DevEngineIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Invalid devEngines.{}", self.engine)
    }
}

// Both devEngines and individual engine declarations use Object.keys.
// An array index is always unrecognized, so the smallest such key wins
// even when a regular property listed earlier would otherwise fail first.
fn first_index(object: &serde_json::Map<String, Value>) -> Option<u32> {
    object
        .keys()
        .filter(|key| !key.starts_with('+') && (key.len() == 1 || !key.starts_with('0')))
        .filter_map(|key| key.parse::<u32>().ok())
        .filter(|&index| index != u32::MAX)
        .min()
}

fn check_dependency(
    engine: &str,
    wanted: &Value,
    current: &Value,
    options: Options,
) -> Result<Option<String>, String> {
    let properties = wanted
        .as_object()
        .ok_or_else(|| format!("Invalid non-object value for \"{engine}\""))?;
    if let Some(prop) = first_index(properties) {
        return Err(format!("Invalid property \"{prop}\" for \"{engine}\""));
    }
    for prop in properties.keys() {
        if !matches!(prop.as_str(), "name" | "version" | "onFail") {
            return Err(format!("Invalid property \"{prop}\" for \"{engine}\""));
        }
    }
    if !properties.contains_key("name") {
        return Err(format!("Missing \"name\" property for \"{engine}\""));
    }
    let read = |key: &str| {
        wanted[key]
            .as_str()
            .ok_or_else(|| format!("Invalid non-string value for \"{key}\" within \"{engine}\""))
    };
    let name = read("name")?;
    let current_name = current["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Unable to determine \"name\" for \"{engine}\""))?;
    if properties.contains_key("onFail") {
        let mode = read("onFail")?;
        if !matches!(mode, "ignore" | "warn" | "error" | "download") {
            return Err(format!("Invalid onFail value \"{mode}\" for \"{engine}\""));
        }
    }
    if name != current_name {
        return Ok(Some(format!(
            "Invalid name \"{name}\" does not match \"{current_name}\" for \"{engine}\""
        )));
    }
    if properties.contains_key("version") {
        let version = read("version")?;
        let installed = current["version"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!("Unable to determine \"version\" for \"{engine}\" \"{name}\"")
            })?;
        if Range::parse(version).is_ok() {
            if !Range::parse_with(version, options)
                .is_ok_and(|r| SemVer::parse_with(installed, options).is_ok_and(|v| r.test(&v)))
            {
                return Ok(Some(format!(
                    "Invalid semver version \"{version}\" does not match \"{installed}\" for \"{engine}\""
                )));
            }
        } else if version != installed {
            return Ok(Some(format!(
                "Invalid version \"{version}\" does not match \"{installed}\" for \"{engine}\""
            )));
        }
    }
    Ok(None)
}

pub fn check_dev_engines(
    wanted: &Value,
    current: &Value,
    options: Options,
) -> Result<Vec<DevEngineIssue>, String> {
    let entries = wanted
        .as_object()
        .ok_or("Invalid non-object value for \"devEngines\"")?;
    if let Some(engine) = first_index(entries) {
        return Err(format!("Invalid property \"devEngines.{engine}\""));
    }
    let mut issues = vec![];
    for (engine, required) in entries {
        if !matches!(
            engine.as_str(),
            "packageManager" | "runtime" | "cpu" | "libc" | "os"
        ) {
            return Err(format!("Invalid property \"devEngines.{engine}\""));
        }
        let deps = required
            .as_array()
            .map_or(std::slice::from_ref(required), Vec::as_slice);
        let Some(last) = deps.last() else { continue };
        let mut errors = vec![];
        for dep in deps {
            if let Some(error) = check_dependency(engine, dep, &current[engine], options)? {
                errors.push(error);
            }
        }
        if errors.len() == deps.len() {
            let mode = last["onFail"].as_str().unwrap_or("error");
            issues.push(DevEngineIssue {
                engine: engine.clone(),
                errors,
                is_warn: mode == "warn",
                is_error: matches!(mode, "error" | "download"),
                current: current[engine].clone(),
                required: required.clone(),
            });
        }
    }
    Ok(issues)
}

// npm/npm-install-checks 510a6fff test/check-dev-engines.js "unrecognized
// property" and "current name does not match, wanted has extra attribute".
#[test]
fn invalid_properties_follow_javascript_key_order() {
    use serde_json::json;

    let current = json!({"runtime":{"name":"node"}});
    for (wanted, message) in [
        (
            json!({"runtime":null,"extra":true,"10":true,"2":true}),
            r#"Invalid property "devEngines.2""#,
        ),
        (
            json!({"runtime":{"name":"other","extra":true,"10":true,"0":true}}),
            r#"Invalid property "0" for "runtime""#,
        ),
        (
            json!({"runtime":{"extra":true,"01":true,"+1":true,"4294967295":true}}),
            r#"Invalid property "extra" for "runtime""#,
        ),
    ] {
        let error = check_dev_engines(&wanted, &current, Options::default()).unwrap_err();
        assert_eq!(error, message);
    }
}
