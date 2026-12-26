//! Read-only owner listing from npm/cli lib/commands/owner.js.
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use std::path::Path;
pub fn owner(args: &[String], _json: bool) -> Result<(), String> {
    let (cfg, args) = super::config::parse_options(args)?;
    let usage = "EUSAGE: mod owner ls [package]";
    let [command, rest @ ..] = args.as_slice() else {
        return Err(usage.into());
    };
    if !matches!(command.as_str(), "ls" | "list") {
        return Err(usage.into());
    }
    let pkg = match rest {
        [] if cfg.get("global") != Some("true") => {
            PackageJson::load(&super::prefix::local_prefix()?)?.content["name"]
                .as_str()
                .ok_or(usage)?
                .to_owned()
        }
        [name] => name.clone(),
        _ => return Err(usage.into()),
    };
    let spec = npa(&pkg, Path::new(".")).map_err(|e| e.to_string())?;
    if !matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag) {
        return Err(usage.into());
    }
    let name = spec.name.as_deref().ok_or(usage)?;
    let url = super::ping::endpoint(
        cfg.registry_for(name),
        spec.escaped_name.as_deref().ok_or(usage)?,
    )?;
    let pack = modpkg_pacote::registry::packument(url.as_str(), &cfg)?;
    let owners = pack["maintainers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|owner| {
            let name = owner["name"].as_str().unwrap_or("undefined");
            let email = owner["email"].as_str().unwrap_or("undefined");
            format!("{} <{}>", name.escape_default(), email.escape_default())
        })
        .collect::<Vec<_>>();
    if owners.is_empty() {
        println!("no admin found");
    } else {
        println!("{}", owners.join("\n"));
    }
    Ok(())
}
