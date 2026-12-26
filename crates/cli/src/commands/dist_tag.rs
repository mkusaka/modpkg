//! Read-only list operation from npm/cli lib/commands/dist-tag.js.
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::path::Path;
pub fn dist_tag(args: &[String], _json: bool) -> Result<(), String> {
    let (cfg, mut fields) = super::config::parse_options(args)?;
    match fields.first().map(String::as_str) {
        Some("ls" | "list" | "l" | "sl") => {
            fields.remove(0);
        }
        Some("add" | "a" | "set" | "s" | "rm" | "r" | "del" | "d" | "remove") => {
            return Err("ENOTSUP: modifying distribution tags".into());
        }
        _ => {}
    }
    let usage = "EUSAGE: mod dist-tag ls [package]";
    let pkg = match fields.as_slice() {
        [] if cfg.get("global") != Some("true") => {
            PackageJson::load(Path::new("."))?.content["name"]
                .as_str()
                .ok_or(usage)?
                .to_owned()
        }
        [name] => name.clone(),
        _ => return Err(usage.into()),
    };
    let spec = modpkg_npm_package_arg::npa(&pkg, Path::new(".")).map_err(|e| e.to_string())?;
    let name = spec.name.as_deref().ok_or(usage)?;
    let escaped = spec.escaped_name.as_deref().ok_or(usage)?;
    let url = super::ping::endpoint(
        cfg.registry_for(name),
        &format!("-/package/{escaped}/dist-tags"),
    )?;
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let tags: Value =
        serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid dist-tags")?;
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
    lines.sort();
    println!("{}", lines.join("\n"));
    Ok(())
}
