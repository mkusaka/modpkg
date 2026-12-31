// Partial Rust port of npm/cli lib/commands/pkg.js.
mod inspect;

use super::workspaces::{Selection, select_implicit};
use crate::utils::queryable;
use modpkg_cli::display::pretty_json;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::io::IsTerminal;

struct Options {
    selection: Selection,
    force: bool,
    json: bool,
    color: bool,
}

fn options(args: &[String], json: bool) -> Result<Options, String> {
    let mut selection = select_implicit(args)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let mut cli = std::collections::BTreeMap::new();
    let mut literal = false;
    let mut next: Option<&str> = None;
    let mut unsupported = false;
    selection.args.retain(|arg| {
        if literal {
            return true;
        }
        if let Some(key) = next.take() {
            cli.insert(key.to_owned(), arg.clone());
            return false;
        }
        let (key, value) = match arg.as_str() {
            "--" => {
                literal = true;
                return false;
            }
            "--location" | "--loglevel" => {
                next = Some(if arg == "--location" {
                    "location"
                } else {
                    "loglevel"
                });
                return false;
            }
            // This list configures npm exec. It never selects a pkg field.
            flag if flag.starts_with("--package=") => {
                let list = cli.entry("package".to_owned()).or_default();
                if !list.is_empty() {
                    list.push_str("\n\n");
                }
                list.push_str(&flag[10..]);
                return false;
            }
            flag if flag.starts_with("--cache=") => ("cache", &flag[8..]),
            flag if flag.starts_with("--registry=") => ("registry", &flag[11..]),
            flag if flag.starts_with("--userconfig=") => ("userconfig", &flag[13..]),
            flag if flag.starts_with("--globalconfig=") => ("globalconfig", &flag[15..]),
            flag if flag.starts_with("--location=") => ("location", &flag[11..]),
            flag if flag.starts_with("--loglevel=") => ("loglevel", &flag[11..]),
            "--silent" | "-s" => ("loglevel", "silent"),
            "--color=always" => ("color", "always"),
            "--color" | "--color=true" | "--no-color=false" => ("color", "true"),
            "--no-color" | "--color=false" | "--no-color=true" => ("color", "false"),
            "--json" | "--json=true" | "--no-json=false" => ("json", "true"),
            "--json=false" | "--no-json" | "--no-json=true" => ("json", "false"),
            "--force=true" | "-f" | "--force" | "--no-force=false" => ("force", "true"),
            "--force=false" | "--no-force" | "--no-force=true" => ("force", "false"),
            "-g" | "--global" | "--global=true" => ("global", "true"),
            "--global=false" | "--no-global" => ("global", "false"),
            "--strict-npmrc" | "--strict-npmrc=true" | "--no-strict-npmrc=false" => {
                ("strict-npmrc", "true")
            }
            "--no-strict-npmrc" | "--no-strict-npmrc=true" | "--strict-npmrc=false" => {
                ("strict-npmrc", "false")
            }
            _ => {
                unsupported |= arg.starts_with('-');
                return true;
            }
        };
        cli.insert(key.to_owned(), value.to_owned());
        false
    });
    let config = modpkg_config::Config::load_with_cli(prefix, &cli).map_err(|e| e.to_string())?;
    crate::base_cmd::warn_force(&config);
    let unknown = crate::utils::cmd_list::cli_unknowns("pkg", args);
    crate::base_cmd::validate_cli(&config, &unknown, |message| eprintln!("mod warn {message}"))?;
    if config.get("global") == Some("true") || config.get("location") == Some("global") {
        return Err("EPKGGLOBAL: There's no package.json file to manage on global mode".into());
    }
    super::run_script::engines::check_project_developer(&config)?;
    let json = config.get("json") == Some("true") || (json && !cli.contains_key("json"));
    let force = config.get("force") == Some("true");
    if unsupported
        || next.is_some()
        || cli
            .get("location")
            .is_some_and(|v| !matches!(v.as_str(), "global" | "user" | "project"))
    {
        return Err(super::help::usage_error("pkg", "Unsupported pkg option"));
    }
    let selection = selection
        .configured_targets(args, &config)?
        .unwrap_or(selection);
    let color = match config.get("color") {
        Some("always") => true,
        Some("true") => std::io::stdout().is_terminal(),
        _ => false,
    };
    Ok(Options {
        selection,
        json,
        force,
        color,
    })
}

// @npmcli/package-json wraps the filesystem error but preserves the
// original syscall, absolute filename and libuv error number.
pub(super) fn load_manifest(
    path: &std::path::Path,
    parse_index: bool,
) -> Result<PackageJson, String> {
    let result = if parse_index {
        PackageJson::load_for_fix(path)
    } else {
        PackageJson::load(path)
    };
    result.map_err(|error| manifest_error(path, error))
}

pub(super) fn load_for_normalize(path: &std::path::Path) -> Result<PackageJson, String> {
    PackageJson::load_for_normalize(path).map_err(|error| manifest_error(path, error))
}

fn manifest_error(path: &std::path::Path, error: String) -> String {
    if error.starts_with("ENOENT: Could not read package.json:") {
        let file = path.join("package.json");
        crate::utils::error_message::missing_manifest(&file)
    } else if error.starts_with("ENOTDIR: Could not read package.json:") {
        crate::utils::error_message::non_directory_manifest(&path.join("package.json"))
    } else {
        error
    }
}

// Validate the complete workspace selection before saving any edits.
fn edit(
    selection: Selection,
    parse_index: bool,
    apply: impl Fn(&mut PackageJson, &[String]) -> Result<(), String>,
) -> Result<(), String> {
    let mut pending = vec![];
    for (_, path) in selection.targets {
        if path.join("package.json").is_symlink() {
            return Err("Refusing to edit a symlinked package.json".into());
        }
        let mut pkg = load_manifest(&path, parse_index)?;
        apply(&mut pkg, &selection.args)?;
        if pkg.filename.as_os_str().is_empty() {
            return Err("No package.json to save to".into());
        }
        pending.push(pkg);
    }
    for mut pkg in pending {
        pkg.save().map_err(|e| format!("package.json: {e}"))?;
    }
    Ok(())
}

// pkg.js first round-trips through JSON. Inspect and workspace string
// interpolation both see JS numbers, including for integer literals.
fn number_text(number: &serde_json::Number) -> String {
    let value = number.as_f64().expect("JSON number");
    ryu_js::Buffer::new().format_finite(value).to_owned()
}

fn workspace_value(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    workspace_value(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
        Value::Number(number) => number_text(number),
        _ => value.to_string(),
    }
}

/// Match the delimiters and control escapes chosen by Node's util.inspect
/// when rendering string values in property lists and object projections.
fn inspect_string(value: &str) -> String {
    use std::fmt::Write;
    let delimiter = if !value.contains('\'') {
        '\''
    } else if !value.contains('"') {
        '"'
    } else if !value.contains('`') && !value.contains("${") {
        '`'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(delimiter);
    for c in value.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if c == delimiter || c == '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => write!(out, "\\x{:02X}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push(delimiter);
    out
}

pub(super) fn inspect_field(v: &Value, color: bool) -> String {
    inspect::render(v, Some(5), color)
}

pub(super) fn inspect_default(v: &Value, color: bool) -> String {
    inspect::render(v, Some(2), color)
}

pub fn get(args: &[String], json: bool) -> Result<(), String> {
    let Options {
        selection,
        json,
        color,
        ..
    } = options(args, json)?;
    let fields = &selection.args;
    let mut aggregate = Vec::new();
    for (name, path) in selection.targets {
        let pkg = load_manifest(&path, false)?.content;
        let mut result = queryable::query_fields(&pkg, fields)?;
        if json {
            if let Some(name) = name {
                aggregate.push((name, result));
            } else {
                normalize_projection(&mut result);
                println!("{}", pretty_json(&result).map_err(|e| e.to_string())?);
                return Ok(());
            }
            continue;
        }
        normalize_projection(&mut result);
        let prefix = name.map(|n| format!("{n} ")).unwrap_or_default();
        if fields.len() == 1
            && let Some(v) = result.get(&fields[0])
        {
            println!(
                "{prefix}{}",
                if prefix.is_empty() {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| inspect_default(v, color))
                } else {
                    workspace_value(v)
                }
            )
        } else if let Some(m) = result.as_object() {
            for (k, v) in m {
                println!("{prefix}{k} = {}", inspect_field(v, color))
            }
        }
    }
    if json {
        let mut aggregate = modpkg_cli::display::keyed_json(aggregate);
        normalize_projection(&mut aggregate);
        println!("{}", pretty_json(&aggregate).map_err(|e| e.to_string())?);
    }
    Ok(())
}

// Enumerate JS array-index names before the other own string properties.
// The sentinel 2^32 - 1 is not itself an array index.
fn property_order(key: &str) -> u32 {
    modpkg_cli::display::array_index(key).unwrap_or(u32::MAX)
}

pub(super) fn order_properties(map: &mut serde_json::Map<String, Value>) {
    if !map.keys().map(|key| property_order(key)).is_sorted() {
        let mut entries: Vec<_> = std::mem::take(map).into_iter().collect();
        entries.sort_by_key(|(key, _)| property_order(key));
        map.extend(entries);
    }
}

// Normalize output projections and edited manifests. Most objects have
// no index keys, so avoid allocating a sorted copy in the common case.
pub(super) fn normalize_projection(value: &mut Value) {
    match value {
        Value::Object(map) => {
            order_properties(map);
            map.values_mut().for_each(normalize_projection);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_projection),
        Value::Number(number) if number.is_f64() => {
            let n = number.as_f64().unwrap();
            if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                *value = Value::from(n as i64);
            }
        }
        _ => {}
    }
}

pub fn execute(args: &[String], json: bool) -> Result<(), String> {
    match args.split_first() {
        Some((cmd, rest)) if cmd == "get" => get(rest, json),
        Some((cmd, rest)) if cmd == "set" => set(rest, json),
        Some((cmd, rest)) if cmd == "delete" => delete(rest, json),
        Some((cmd, rest)) if cmd == "fix" => fix(rest, json),
        _ => {
            options(args, json)?;
            Err(super::help::usage_error("pkg", ""))
        }
    }
}

pub fn set(args: &[String], json: bool) -> Result<(), String> {
    let Options {
        selection,
        force,
        json,
        ..
    } = options(args, json)?;
    let usage = || super::help::usage_error("pkg", "npm pkg set expects a key=value pair of args.");
    if selection.args.is_empty() {
        return Err(usage());
    }
    edit(selection, false, |pkg, args| {
        let mut content = pkg.content.clone();
        for arg in args {
            let (key, raw) = arg
                .split_once('=')
                .filter(|(key, value)| !key.is_empty() && !value.is_empty())
                .ok_or_else(usage)?;
            let value = if json {
                let mut v = serde_json::from_str(raw).map_err(|e| format!("EJSONPARSE: {e}"))?;
                normalize_projection(&mut v);
                v
            } else {
                Value::String(raw.into())
            };
            queryable::setter(&mut content, key, Some(value), force)?;
        }
        normalize_projection(&mut content);
        pkg.replace(content)
    })
}

pub fn delete(args: &[String], json: bool) -> Result<(), String> {
    let selection = options(args, json)?.selection;
    let usage = || super::help::usage_error("pkg", "npm pkg delete expects key args.");
    if selection.args.is_empty() {
        return Err(usage());
    }
    edit(selection, false, |pkg, args| {
        let mut content = pkg.content.clone();
        for key in args {
            // npm checks individual keys after reading the manifest.
            if key.is_empty() {
                return Err(usage());
            }
            queryable::setter(&mut content, key, None, false)?;
        }
        normalize_projection(&mut content);
        pkg.replace(content)
    })
}

pub fn fix(args: &[String], json: bool) -> Result<(), String> {
    let selection = options(args, json)?.selection;
    // npm fixes the selected manifests regardless of positional operands.
    // options() still validates flags before any manifest can be edited.
    edit(selection, true, |pkg, _| pkg.fix())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_index_names_sort_before_stable_named_fields() {
        let mut value = json!([{
            "z": 1.0, "10": 1e3, "02": 2, "4294967295": 3, "0": 4, "2": 5,
            "+1": 6, "4294967294": 7, "-0": 8, "a": 9
        }]);
        normalize_projection(&mut value);
        assert_eq!(
            value.to_string(),
            r#"[{"0":4,"2":5,"10":1000,"4294967294":7,"z":1,"02":2,"4294967295":3,"+1":6,"-0":8,"a":9}]"#
        );
    }
}
