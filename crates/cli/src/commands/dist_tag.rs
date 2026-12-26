//! Distribution tag commands from npm/cli lib/commands/dist-tag.js.
use modpkg_npm_package_arg::{Kind, npa, resolve};
use modpkg_npm_registry_fetch::{delete, get_with_config, put_json};
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::path::Path;
pub fn dist_tag(args: &[String], _json: bool) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    let (cfg, mut fields) = super::config::parse_options(&selection.args)?;
    let usage =
        "EUSAGE: mod dist-tag add <package>@<version> [tag] | rm <package> <tag> | ls [package]";
    let change = match fields.first().map(String::as_str) {
        Some("add" | "a" | "set" | "s") => Some(true),
        Some("rm" | "r" | "del" | "d" | "remove") => Some(false),
        Some("ls" | "list" | "l" | "sl") => {
            fields.remove(0);
            None
        }
        _ => None,
    };
    if change.is_some() {
        fields.remove(0);
    }
    if change.is_none()
        && selection.workspace_prefix.is_some()
        && (fields.is_empty() || matches!(fields.as_slice(),[s] if s=="."||s.starts_with(".@")))
    {
        let mut result = Ok(());
        for (name, _) in selection.targets {
            let name = name.ok_or(usage)?;
            println!("{}:", name.escape_default());
            if let Err(e) = run(&cfg, &[name], None, usage) {
                result = Err(e);
            }
        }
        return result;
    }
    run(&cfg, &fields, change, usage)
}
fn run(
    cfg: &modpkg_config::Config,
    fields: &[String],
    change: Option<bool>,
    usage: &str,
) -> Result<(), String> {
    let dry_run = cfg.get("dry-run") == Some("true");
    let fields = if change.is_none() && matches!(fields,[s] if s=="."||s.starts_with(".@")) {
        &[]
    } else {
        fields
    };
    let pkg = match fields {
        [] if change.is_none() && cfg.get("global") != Some("true") => {
            PackageJson::load(Path::new("."))?.content["name"]
                .as_str()
                .ok_or(usage)?
                .to_owned()
        }
        [name] if change != Some(false) => name.clone(),
        [name, _] if change.is_some() => name.clone(),
        _ => return Err(usage.into()),
    };
    let spec = npa(&pkg, Path::new(".")).map_err(|e| e.to_string())?;
    if !matches!(spec.kind, Kind::Version | Kind::Tag | Kind::Range) {
        return Err(usage.into());
    }
    let name = spec.name.as_deref().ok_or(usage)?;
    let escaped = spec.escaped_name.as_deref().ok_or(usage)?;
    let mut url = super::ping::endpoint(
        cfg.registry_for(name),
        &format!("-/package/{escaped}/dist-tags"),
    )?;
    let tag = fields
        .get(1)
        .map(String::as_str)
        .or_else(|| cfg.get("tag"))
        .unwrap_or("latest")
        .trim();
    if let Some(add) = change {
        if add && spec.kind != Kind::Version || tag.is_empty() {
            return Err(usage.into());
        }
        if modpkg_node_semver::valid_range(tag).is_some() {
            return Err("Tag name must not be a valid SemVer range".into());
        }
        if !resolve(Some(name), tag, Path::new(".")).is_ok_and(|s| s.kind == Kind::Tag)
            || matches!(tag, "." | ".." | "_etag")
        {
            return Err("EINVALIDTAGNAME: invalid distribution tag".into());
        }
        if !dry_run {
            super::deprecate::check_registry(cfg, &url)?;
        }
    }
    let raw = get_with_config(url.as_str(), cfg).map_err(|e| e.to_string())?;
    let tags: Value = serde_json::from_slice(&raw).map_err(|_| "EJSONPARSE: invalid dist-tags")?;
    let mut lines = tags
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "_etag")
        .filter_map(|(k, v)| v.as_str().map(|s| format!("{k}: {s}")))
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err(format!("No dist-tags found for {name}"));
    }
    if lines.iter().any(|s| s.chars().any(char::is_control)) {
        return Err("invalid distribution tag data".into());
    }
    if let Some(add) = change {
        url.path_segments_mut()
            .map_err(|_| "Invalid registry URL")?
            .push(tag);
        let current = tags[tag].as_str();
        if add {
            let version = &spec.raw_spec;
            if current == Some(version.as_str()) {
                eprintln!("mod warn dist-tag add {tag} is already set to version {version}");
                return Ok(());
            }
            let body = serde_json::to_vec(version).unwrap();
            if !dry_run {
                put_json(url.as_str(), cfg, &body).map_err(|e| e.to_string())?;
            }
            println!("+{tag}: {name}@{version}");
        } else {
            let version = current.ok_or_else(|| format!("{tag} is not a dist-tag on {name}"))?;
            if !dry_run {
                delete(url.as_str(), cfg).map_err(|e| e.to_string())?;
            }
            println!("-{tag}: {name}@{version}");
        }
    } else {
        lines.sort();
        println!("{}", lines.join("\n"));
    }
    Ok(())
}
