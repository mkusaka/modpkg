// Partial Rust port of npm/cli lib/commands/pkg.js.
use crate::utils::queryable;
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::path::Path;
fn inspect(v: &Value) -> String {
    match v {
        Value::String(s) => format!(
            "'{}'",
            s.replace('\\', "\\\\")
                .replace('\'', "\\'")
                .replace('\n', "\\n")
        ),
        Value::Array(a) if !a.is_empty() => format!(
            "[ {} ]",
            a.iter().map(inspect).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) if !m.is_empty() => format!(
            "{{ {} }}",
            m.iter()
                .map(|(k, v)| {
                    let key = if !k.is_empty()
                        && !k.starts_with(|c: char| c.is_ascii_digit())
                        && k.chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
                    {
                        k.clone()
                    } else {
                        inspect(&Value::String(k.clone()))
                    };
                    format!("{key}: {}", inspect(v))
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => v.to_string(),
    }
}
pub fn get(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    let fields = &selection.args;
    if fields.iter().any(|arg| arg.starts_with('-')) {
        return Err("EUSAGE: unsupported pkg get option".into());
    }
    let mut aggregate = serde_json::json!({});
    for (name, path) in selection.targets {
        let pkg = PackageJson::load(&path)?.content;
        let result = queryable::query(&pkg, fields)?;
        if json {
            if let Some(name) = name {
                aggregate[name] = result
            } else {
                aggregate = result
            }
            continue;
        }
        let prefix = name.map(|n| format!("{n} ")).unwrap_or_default();
        if fields.len() == 1
            && let Some(v) = result.get(&fields[0])
        {
            println!(
                "{prefix}{}",
                v.as_str().map(str::to_owned).unwrap_or_else(|| inspect(v))
            )
        } else if let Some(m) = result.as_object() {
            for (k, v) in m {
                println!("{prefix}{k} = {}", inspect(v))
            }
        }
    }
    if json {
        println!("{aggregate:#}")
    }
    Ok(())
}

pub fn set(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    for (_, path) in selection.targets {
        set_at(&path, &selection.args, json)?
    }
    Ok(())
}
fn set_at(path: &Path, args: &[String], json: bool) -> Result<(), String> {
    let usage = "EUSAGE: npm pkg set expects a key=value pair of args.";
    let force = args.iter().any(|arg| arg == "--force");
    if args.iter().all(|arg| arg == "--force") {
        return Err(usage.into());
    }
    let mut pkg = PackageJson::load(path)?;
    let mut content = pkg.content.clone();
    for arg in args.iter().filter(|arg| arg.as_str() != "--force") {
        let (key, raw) = arg
            .split_once('=')
            .filter(|(key, value)| !key.is_empty() && !value.is_empty() && !key.starts_with('-'))
            .ok_or(usage)?;
        let value = if json {
            serde_json::from_str(raw).map_err(|e| format!("EJSONPARSE: {e}"))?
        } else {
            Value::String(raw.into())
        };
        queryable::setter(&mut content, key, Some(value), force)?;
    }
    pkg.replace(content)?;
    pkg.save().map_err(|e| format!("package.json: {e}"))
}

pub fn delete(args: &[String], _json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    for (_, path) in selection.targets {
        delete_at(&path, &selection.args)?
    }
    Ok(())
}
fn delete_at(path: &Path, args: &[String]) -> Result<(), String> {
    if args.is_empty()
        || args
            .iter()
            .any(|key| key.is_empty() || key.starts_with('-'))
    {
        return Err("EUSAGE: npm pkg delete expects key args.".into());
    }
    let mut pkg = PackageJson::load(path)?;
    let mut content = pkg.content.clone();
    for key in args {
        queryable::setter(&mut content, key, None, false)?;
    }
    pkg.replace(content)?;
    pkg.save().map_err(|e| format!("package.json: {e}"))
}

pub fn fix(args: &[String], _json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    if !selection.args.is_empty() {
        return Err("EUSAGE: pkg fix expects no arguments".into());
    }
    for (_, path) in selection.targets {
        let mut pkg = PackageJson::load(&path)?;
        pkg.fix()?;
        pkg.save().map_err(|e| e.to_string())?;
    }
    Ok(())
}
