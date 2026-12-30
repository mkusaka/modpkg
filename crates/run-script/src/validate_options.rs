//! npm/run-script lib/validate-options.js at the untyped input boundary.
use crate::RunOptions;
use serde_json::Value;

#[derive(Debug, Eq, PartialEq)]
pub struct TypeError(&'static str);

impl TypeError {
    pub fn name(&self) -> &'static str {
        "TypeError"
    }
}

impl std::fmt::Display for TypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for TypeError {}

const ENV: TypeError = TypeError("invalid env option provided to runScript");
const STDIO: TypeError = TypeError("invalid stdio option provided to runScript");
const ARGS: TypeError = TypeError("invalid args option provided to runScript");

pub fn validate_options(options: &Value) -> Result<(), TypeError> {
    if !options.is_object() && !options.is_array() {
        return Err(TypeError("invalid options object provided to runScript"));
    }
    if options["event"].as_str().is_none_or(str::is_empty) {
        return Err(TypeError("valid event not provided to runScript"));
    }
    if options["path"].as_str().is_none_or(str::is_empty) {
        return Err(TypeError("valid path not provided to runScript"));
    }
    if options.get("scriptShell").is_some_and(|v| !v.is_string()) {
        return Err(TypeError(
            "invalid scriptShell option provided to runScript",
        ));
    }
    if options
        .get("env")
        .is_some_and(|v| !v.is_object() && !v.is_array())
    {
        return Err(ENV);
    }
    if options
        .get("stdio")
        .is_some_and(|v| !v.is_string() && !v.is_array())
    {
        return Err(STDIO);
    }
    if let Some(args) = options.get("args")
        && args
            .as_array()
            .is_none_or(|values| values.iter().any(|arg| !arg.is_string()))
    {
        return Err(ARGS);
    }
    if options.get("cmd").is_some_and(|v| !v.is_string()) {
        return Err(TypeError("invalid cmd option provided to runScript"));
    }
    Ok(())
}

// Node stringifies caller-supplied environment values at spawn time. This
// differs from npm's recursive flattening of the manifest's package fields.
pub(super) fn js_text(value: &Value) -> Result<String, TypeError> {
    let mut text = String::new();
    append_text(value, &mut text)?;
    Ok(text)
}

// Array.toString delegates to join. Write nested scalars directly into
// the same buffer, preserving separators even for null and empty arrays.
fn append_text(value: &Value, text: &mut String) -> Result<(), TypeError> {
    match value {
        Value::String(s) => text.push_str(s),
        Value::Number(n) => crate::package_envs::append_number(n, text),
        Value::Object(map) if map.contains_key("toString") => return Err(ENV),
        Value::Object(_) => text.push_str("[object Object]"),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                if !item.is_null() {
                    append_text(item, text)?;
                }
            }
        }
        Value::Null => text.push_str("null"),
        Value::Bool(value) => text.push_str(if *value { "true" } else { "false" }),
    }
    Ok(())
}

// npm/cli 7acc3775 @npmcli/run-script/lib/make-spawn-args.js forwards
// explicit env values for Node to stringify, including Number rounding.
#[test]
fn nested_spawn_values_preserve_scalar_and_join_conversion() {
    let values = serde_json::json!([
        "",
        [-0.0, 1e21, 1e-7, 9007199254740993_u64],
        true,
        null,
        {},
        [false, []]
    ]);
    let expected = ",0,1e+21,1e-7,9007199254740992,true,,[object Object],false,";
    assert_eq!(js_text(&values).unwrap(), expected);
    assert_eq!(js_text(&Value::Null).unwrap(), "null");
}

// npm/run-script v11.0.0 test/make-spawn-args.js "provided env",
// extended to the Node string conversion of nested arrays.
#[test]
fn nested_environment_arrays_join_nulls_as_empty_fields() {
    let values = serde_json::json!(["a", [null, "b", []], [true, false], {}, null]);
    let expected = "a,,b,,true,false,[object Object],";
    assert_eq!(js_text(&values).unwrap(), expected);
    let invalid = serde_json::json!(["a", [{"toString":false}]]);
    assert_eq!(js_text(&invalid), Err(ENV));
}

fn env_entry(key: &str, value: &Value) -> Result<String, TypeError> {
    // set-path.js filters falsy PATH values before calling split on the rest.
    // make-spawn-args.js also falls back to the bundled node-gyp for
    // falsy environment values. Neither field stringifies a false or zero.
    if key.eq_ignore_ascii_case("path") || key.eq_ignore_ascii_case("npm_config_node_gyp") {
        return match value {
            Value::String(s) => Ok(s.clone()),
            Value::Null | Value::Bool(false) => Ok(String::new()),
            Value::Number(n) if n.as_f64() == Some(0.0) => Ok(String::new()),
            _ => Err(ENV),
        };
    }
    js_text(value)
}

impl TryFrom<&Value> for RunOptions {
    type Error = TypeError;

    /// Convert supported JSON fields without starting a subprocess. Native
    /// execution requires a uniform stdio mode.
    fn try_from(options: &Value) -> Result<Self, Self::Error> {
        validate_options(options)?;
        let mut result = Self::new(
            std::path::Path::new(options["path"].as_str().unwrap()),
            options["event"].as_str().unwrap(),
        );
        result.cmd = options["cmd"].as_str().map(str::to_owned);
        result.script_shell = options["scriptShell"].as_str().map(Into::into);
        result.node_gyp = options["nodeGyp"].as_str().map(Into::into);
        if let Some(paths) = options["binPaths"].as_array() {
            for path in paths {
                let path = path
                    .as_str()
                    .ok_or(TypeError("invalid binPaths option provided to runScript"))?;
                result.bin_paths.push(path.into());
            }
        }
        if let Some(args) = options["args"].as_array() {
            for arg in args {
                result.args.push(arg.as_str().ok_or(ARGS)?.to_owned());
            }
        }
        match options.get("env") {
            Some(Value::Object(env)) => {
                for (key, value) in env {
                    result.env.insert(key.clone(), env_entry(key, value)?);
                }
            }
            Some(Value::Array(env)) => {
                for (index, value) in env.iter().enumerate() {
                    result.env.insert(index.to_string(), js_text(value)?);
                }
            }
            _ => {}
        }
        if let Some(stdio) = options.get("stdio") {
            // A numeric descriptor inherits only when it refers to its
            // own standard stream. Never turn redirections into inherit.
            result.inherit = stdio == "inherit"
                || stdio.as_array().is_some_and(|items| {
                    items.len() == 3
                        && items.iter().enumerate().all(|(fd, value)| {
                            value == "inherit" || value.as_f64() == Some(fd as f64)
                        })
                });
            // Node maps missing, null and negative descriptors to pipes.
            // Mixed modes and additional descriptors need richer spawn options.
            let piped = stdio == "pipe"
                || stdio.as_array().is_some_and(|items| {
                    items.len() <= 3
                        && items.iter().all(|v| {
                            v.is_null() || v == "pipe" || v.as_f64().is_some_and(|fd| fd < 0.0)
                        })
                });
            if !result.inherit && !piped {
                return Err(STDIO);
            }
        }
        Ok(result)
    }
}
