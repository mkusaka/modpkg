//! Registry selection and field projection from npm/cli lib/commands/view.js.
use crate::utils::queryable;
use modpkg_node_semver::{Options, Range, SemVer};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Map, Value};
use std::path::Path;

fn cleanup(v: &mut Value) {
    if let Some(a) = v.as_array_mut() {
        for item in a {
            cleanup(item);
        }
    } else if let Some(m) = v.as_object()
        && m.len() <= 3
        && let Some(name) = v["name"].as_str()
    {
        let email = v["email"].as_str();
        let url = v["url"].as_str();
        if m.len() == 1 + usize::from(email.is_some()) + usize::from(url.is_some())
            || v.get("trustedPublisher").is_some()
        {
            *v = format!(
                "{name}{}{}",
                email.map(|e| format!(" <{e}>")).unwrap_or_default(),
                url.map(|u| format!(" ({u})")).unwrap_or_default()
            )
            .into();
        }
    }
}
fn select(
    mut pack: Value,
    spec: &str,
    fields: &[String],
    pretty: bool,
) -> Result<Vec<(String, Value)>, String> {
    if let Some(u) = pack["time"].get("unpublished") {
        return Err(format!(
            "E404: {}: Unpublished on {}",
            pack["_id"].as_str().unwrap_or("unknown"),
            u["time"].as_str().unwrap_or("unknown date")
        ));
    }
    let want = pack["dist-tags"][spec].as_str().unwrap_or(spec).to_string();
    let range = Range::parse_with(
        &want,
        Options {
            loose: true,
            include_prerelease: false,
        },
    )
    .ok();
    let all = pack["versions"].take();
    let mut sorted = all
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .filter_map(|s| SemVer::parse(s).ok().map(|v| (v, s)))
        .collect::<Vec<_>>();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    pack["versions"] = Value::Array(
        sorted
            .iter()
            .map(|(_, s)| Value::String((*s).clone()))
            .collect(),
    );
    let common = pack
        .as_object_mut()
        .ok_or("EJSONPARSE: expected registry metadata")?;
    let readme = fields.iter().any(|f| f == "readme");
    if !readme {
        common.shift_remove("readme");
    }
    let mut rows = vec![];
    let mut matched = false;
    for (key, m) in all.as_object().into_iter().flatten() {
        if !range
            .as_ref()
            .is_some_and(|r| SemVer::parse_with(key, r.options).is_ok_and(|v| r.test(&v)))
        {
            continue;
        }
        matched = true;
        let mut data = common.clone();
        for (k, v) in m.as_object().into_iter().flatten() {
            if k != "readme" || !readme {
                data.insert(k.clone(), v.clone());
            }
        }
        let mut result = queryable::query(&Value::Object(data), fields)?;
        if let Some(obj) = result.as_object_mut() {
            if obj.is_empty() {
                continue;
            }
            if !pretty {
                for item in obj.values_mut() {
                    cleanup(item);
                }
            }
        }
        rows.push((key.clone(), result));
    }
    if !matched && want != "latest" {
        return Err(format!(
            "E404: {}@{want}: No match found for version {want}",
            pack["_id"].as_str().unwrap_or("unknown")
        ));
    }
    Ok(rows)
}

fn json_result(rows: Vec<(String, Value)>) -> Value {
    let first = rows
        .first()
        .and_then(|(_, r)| r.as_object())
        .filter(|m| m.len() == 1)
        .and_then(|m| m.keys().next())
        .cloned();
    let mut result = rows
        .into_iter()
        .map(|(_, mut row)| {
            if let Some(k) = &first {
                row[k].take()
            } else {
                row
            }
        })
        .collect::<Vec<_>>();
    if result.len() == 1 && result[0].is_array() {
        result.remove(0)
    } else {
        Value::Array(result)
    }
}
fn printable(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn format_bytes(n: u64) -> String {
    if n < 1000 {
        return format!("{n} B");
    }
    let (divisor, unit) = if n < 999_950 {
        (1_000., "kB")
    } else if n < 999_950_000 {
        (1_000_000., "MB")
    } else {
        (1_000_000_000., "GB")
    };
    format!("{:.1} {unit}", n as f64 / divisor)
}
mod display;
pub fn view(args: &[String], json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    let (cfg, mut fields) = super::config::parse_options(&selection.args)?;
    let mut pkg = if fields.is_empty() {
        ".".to_owned()
    } else {
        fields.remove(0)
    };
    if pkg == "." || pkg.starts_with(".@") {
        if cfg.get("global") == Some("true") {
            return Err("Cannot use view command in global mode.".into());
        }
        if selection.workspace_prefix.is_some() {
            let mut values = Map::new();
            let mut failure = None;
            for (name, _) in selection.targets {
                let label = format!("{}{}", name.ok_or("Missing workspace name")?, &pkg[1..]);
                if !json && !fields.is_empty() {
                    println!("{}:", label.escape_default());
                }
                match render(&cfg, &label, &fields, json) {
                    Ok(Some(result)) => {
                        values.insert(label, result);
                    }
                    Ok(None) => {}
                    Err(e) => failure = Some(e),
                }
            }
            if json && !values.is_empty() {
                println!("{}", serde_json::to_string_pretty(&values).unwrap());
            }
            return failure.map_or(Ok(()), Err);
        }
        let data = PackageJson::load(&super::prefix::local_prefix()?)?;
        let name = data.content["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Invalid package.json, no \"name\" field")?;
        pkg = format!("{name}{}", &pkg[1..]);
    }
    if selection.workspace_prefix.is_some() {
        eprintln!("mod warn Ignoring workspaces for specified package(s)");
    }
    if let Some(result) = render(&cfg, &pkg, &fields, json)? {
        println!("{}", serde_json::to_string_pretty(&result).unwrap());
    }
    Ok(())
}
fn render(
    cfg: &modpkg_config::Config,
    pkg: &str,
    fields: &[String],
    json: bool,
) -> Result<Option<Value>, String> {
    let n = npa(pkg, Path::new(".")).map_err(|e| e.to_string())?;
    let n = n.sub_spec.as_deref().unwrap_or(&n);
    if n.kind == Kind::Git && cfg.get("allow-git") == Some("none") {
        return Err(format!(
            "EALLOWGIT: {}: Fetching packages of type \"git\" have been disabled",
            n.save_spec.as_deref().unwrap_or(pkg)
        ));
    }
    if !matches!(n.kind, Kind::Version | Kind::Range | Kind::Tag) {
        return Err("ENOTSUP: expected a registry package".into());
    }
    let name = n.name.as_deref().ok_or("EUSAGE: expected package name")?;
    let url = super::ping::endpoint(
        cfg.registry_for(name),
        n.escaped_name.as_deref().ok_or("invalid registry name")?,
    )?;
    let pack = modpkg_pacote::registry::packument(url.as_str(), cfg)?;
    if !pack.is_object() {
        return Err("EJSONPARSE: expected registry metadata".into());
    }
    let wanted = if n.raw_spec == "*" {
        cfg.get("tag").unwrap_or("latest")
    } else {
        &n.raw_spec
    };
    let pretty = !json && fields.is_empty();
    let metadata = if pretty {
        let mut common = pack.clone();
        common.as_object_mut().unwrap().shift_remove("versions");
        common
    } else {
        Value::Null
    };
    let rows = select(pack, wanted, fields, pretty)?;
    if rows.is_empty() {
        return Ok(None);
    }
    if json {
        return Ok(Some(json_result(rows)));
    }
    for (v, row) in &rows {
        if fields.is_empty() {
            display::summary(cfg, name, v, row, &metadata);
            continue;
        }
        if let Some(obj) = row.as_object() {
            for (k, val) in obj {
                let version = if rows.len() > 1 {
                    format!("{name}@{v} ")
                } else {
                    String::new()
                };
                let field = if obj.len() > 1 {
                    format!("{k} = ")
                } else {
                    String::new()
                };
                let val = val
                    .as_array()
                    .filter(|a| a.len() == 1)
                    .map_or(val, |a| &a[0]);
                let value = if let Some(s) = val.as_str()
                    && version.is_empty()
                    && field.is_empty()
                {
                    printable(s)
                } else {
                    display::inspect(val, matches!(cfg.get("color"), Some("always" | "true")))
                };
                println!("{}{value}", printable(&format!("{version}{field}")));
            }
        }
    }
    Ok(None)
}

// Completion never fetches on shell input. Enumerate fields only when the
// packument is already available in the registry cache.
pub(super) fn completion(raw: &str) -> Option<Vec<String>> {
    let spec = npa(raw, Path::new(".")).ok()?;
    let name = spec.name.as_deref()?;
    let (cfg, _) = super::config::parse_options(&["--offline".into()]).ok()?;
    let url = super::ping::endpoint(cfg.registry_for(name), spec.escaped_name.as_deref()?).ok()?;
    let mut doc = modpkg_pacote::registry::packument(url.as_str(), &cfg).ok()?;
    let version = doc["dist-tags"][cfg.get("tag").unwrap_or("latest")].as_str()?;
    let latest = doc["versions"][version].clone();
    let mut versions = doc["versions"]
        .as_object()?
        .keys()
        .filter_map(|v| SemVer::parse(v).ok())
        .collect::<Vec<_>>();
    versions.sort();
    doc["versions"] = Value::Array(versions.into_iter().map(|v| v.to_string().into()).collect());
    fn fields(data: &Value, base: &str, out: &mut Vec<String>) {
        for (key, v) in data.as_object().into_iter().flatten() {
            if key.starts_with('_') || key.contains('.') {
                continue;
            }
            let name = if base.is_empty() {
                key.clone()
            } else {
                format!("{base}.{key}")
            };
            out.push(name.clone());
            if let Some(items) = v.as_array() {
                for (i, val) in items.iter().enumerate() {
                    if val.is_object() {
                        fields(val, &name, out);
                    } else {
                        out.push(format!("{name}[{i}]"));
                    }
                }
            } else if v.is_object() {
                fields(v, &name, out);
            }
        }
    }
    let mut out = vec![];
    fields(&doc, "", &mut out);
    fields(&latest, "", &mut out);
    Some(out)
}
