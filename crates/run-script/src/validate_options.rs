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

impl TryFrom<&Value> for RunOptions {
    type Error = TypeError;

    /// Convert supported JSON fields without starting a subprocess. Native
    /// execution requires string environment values and a uniform stdio mode.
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
        if let Some(env) = options.get("env") {
            for (key, value) in env.as_object().ok_or(ENV)? {
                result
                    .env
                    .insert(key.clone(), value.as_str().ok_or(ENV)?.into());
            }
        }
        if let Some(stdio) = options.get("stdio") {
            let mode = |name: &str| {
                stdio == name
                    || stdio
                        .as_array()
                        .is_some_and(|a| a.len() == 3 && a.iter().all(|v| v == name))
            };
            result.inherit = mode("inherit");
            if !result.inherit && !mode("pipe") {
                return Err(STDIO);
            }
        }
        Ok(result)
    }
}
