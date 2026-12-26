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
fn select(mut pack: Value, spec: &str, fields: &[String]) -> Result<Vec<(String, Value)>, String> {
    if let Some(u) = pack["time"].get("unpublished") {
        return Err(format!(
            "E404: Unpublished on {}",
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
            for item in obj.values_mut() {
                cleanup(item);
            }
        }
        rows.push((key.clone(), result));
    }
    if !matched && want != "latest" {
        return Err(format!("E404: No match found for version {want}"));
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
fn summary(name: &str, version: &str, row: &Value) {
    let deps = row["dependencies"].as_object().map(Map::len).unwrap_or(0);
    let count = row["versions"].as_array().map(Vec::len).unwrap_or(0);
    let license = row["license"]
        .as_str()
        .or_else(|| row["license"]["type"].as_str())
        .unwrap_or("Proprietary");
    let dep_count = if deps == 0 {
        "none".into()
    } else {
        deps.to_string()
    };
    println!(
        "\n{name}@{version} | {} | deps: {dep_count} | versions: {count}",
        printable(license)
    );
    for key in ["description", "homepage"] {
        if let Some(s) = row[key].as_str().or_else(|| row[key]["url"].as_str()) {
            println!("{}", printable(s));
        }
    }
    if let Some(s) = row["deprecated"].as_str() {
        println!("\nDEPRECATED!! - {}", printable(s));
    }
    if let Some(keywords) = row["keywords"].as_array().filter(|a| !a.is_empty()) {
        println!(
            "\nkeywords: {}",
            keywords
                .iter()
                .filter_map(Value::as_str)
                .map(printable)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if let Some(bin) = row["bin"].as_object().filter(|m| !m.is_empty()) {
        println!(
            "\nbin: {}",
            bin.keys()
                .map(|s| printable(s))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if let Some(dist) = row["dist"].as_object() {
        println!("\ndist");
        for key in ["tarball", "shasum", "integrity"] {
            if let Some(s) = dist.get(key).and_then(Value::as_str) {
                println!(".{key}: {}", printable(s));
            }
        }
        if let Some(size) = dist
            .get("unpackedSize")
            .and_then(Value::as_u64)
            .filter(|s| *s > 0)
        {
            println!(".unpackedSize: {}", format_bytes(size));
        }
    }
    if let Some(deps) = row["dependencies"].as_object().filter(|m| !m.is_empty()) {
        println!("\ndependencies:");
        let lines = deps
            .iter()
            .take(24)
            .filter_map(|(k, v)| Some(printable(&format!("{k}: {}", v.as_str()?))))
            .collect::<Vec<_>>();
        println!("{}", lines.join(", "));
        if deps.len() > 24 {
            println!("(...and {} more.)", deps.len() - 24);
        }
    }
    if let Some(maintainers) = row["maintainers"]
        .as_array()
        .filter(|items| !items.is_empty())
    {
        println!("\nmaintainers:");
        for person in maintainers.iter().filter_map(Value::as_str) {
            println!("- {}", printable(person));
        }
    }
    if let Some(tags) = row["dist-tags"].as_object().filter(|m| !m.is_empty()) {
        let mut entries = tags
            .iter()
            .filter_map(|(tag, v)| Some((tag, v.as_str()?)))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(tag, v)| {
            std::cmp::Reverse((
                tag.as_str() == "latest",
                row["time"][*v]
                    .as_str()
                    .and_then(modpkg_npm_pick_manifest::timestamp)
                    .unwrap_or(0),
                tag.to_string(),
            ))
        });
        println!("\ndist-tags:");
        for (tag, v) in entries.iter().take(5) {
            println!("{}: {}", printable(tag), printable(v));
        }
        if entries.len() > 5 {
            println!("(...and {} more.)", entries.len() - 5);
        }
    }
    if let Some(publisher) = row["_npmUser"].as_str() {
        println!("\npublished by {}", printable(publisher));
    }
}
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
            if json {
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
    let rows = select(pack, wanted, fields)?;
    if rows.is_empty() {
        return Ok(None);
    }
    if json {
        return Ok(Some(json_result(rows)));
    }
    for (v, row) in &rows {
        if fields.is_empty() {
            summary(name, v, row);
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
                let value = if let Some(s) = val.as_str() {
                    if version.is_empty() && field.is_empty() {
                        s.into()
                    } else {
                        format!("'{s}'")
                    }
                } else {
                    val.to_string()
                };
                println!("{}", printable(&format!("{version}{field}{value}")));
            }
        }
    }
    Ok(None)
}
