//! Port of npm/cli lib/commands/owner.js.
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::path::Path;

const USAGE: &str = "EUSAGE: mod owner ls [package] | add <user> [package] | rm <user> [package]";
pub fn owner(args: &[String], _json: bool) -> Result<(), String> {
    let package_args = super::workspaces::package_args(args)?;
    let (cfg, fields) = super::config::parse_project_if(
        &package_args,
        super::workspaces::explicit_switch(args),
        None,
        None,
        |action| matches!(action, Some("ls" | "list")),
    )?;
    let [command, rest @ ..] = fields.as_slice() else {
        return Err(USAGE.into());
    };
    let (operation, package) = match (command.as_str(), rest) {
        ("ls" | "list", packages) if packages.len() <= 1 => (None, packages.first()),
        ("add" | "rm" | "remove", [raw, packages @ ..]) if packages.len() <= 1 => {
            let (user, team) = super::access::entity(raw)?;
            if team.is_some() {
                return Err(USAGE.into());
            }
            (Some((user, command == "add")), packages.first())
        }
        _ => return Err(USAGE.into()),
    };
    let selection = if operation.is_none() {
        super::config::log_discovery(&cfg);
        match super::workspaces::select_for_package(args, &cfg)? {
            Some(selection) => selection,
            None => super::workspaces::select(args)?,
        }
    } else {
        super::workspaces::select(args)?
    };
    let listed_member = command == "list" && selection.workspace_prefix.is_some();
    if let Some(pkg) = package.filter(|_| !listed_member) {
        let implicit = operation.is_none() && !cfg.get_all("workspace").is_empty();
        if selection.workspace_prefix.is_some()
            && !implicit
            && cfg.get("loglevel") != Some("silent")
        {
            eprintln!("mod warn Ignoring specified workspace(s)");
        }
        return run(&cfg, pkg, operation);
    }
    if cfg.get("global") == Some("true") {
        return Err(USAGE.into());
    }
    for (name, dir) in selection.targets {
        let pkg = match name {
            Some(name) => name,
            None => PackageJson::load(&dir).map_err(|_| USAGE)?.content["name"]
                .as_str()
                .ok_or(USAGE)?
                .to_owned(),
        };
        run(&cfg, &pkg, operation)?;
    }
    Ok(())
}
fn run(cfg: &Config, pkg: &str, operation: Option<(&str, bool)>) -> Result<(), String> {
    let usage = USAGE;
    let spec = npa(pkg, Path::new(".")).map_err(|e| e.to_string())?;
    if !matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag) {
        return Err(usage.into());
    }
    let name = spec.name.as_deref().ok_or(usage)?;
    let url = super::ping::endpoint(
        cfg.registry_for(name),
        spec.escaped_name.as_deref().ok_or(usage)?,
    )?;
    if let Some((user, add)) = operation {
        return change(cfg, name, &url, user, add);
    }
    let pack = modpkg_pacote::registry::packument(url.as_str(), cfg).inspect_err(|_| {
        eprintln!("mod error owner ls Couldn't get owner data {name}");
    })?;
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

fn change(cfg: &Config, name: &str, url: &url::Url, user: &str, add: bool) -> Result<(), String> {
    use super::access::read;
    let dry = cfg.get("dry-run") == Some("true");
    if !dry {
        super::deprecate::check_registry(cfg, url)?;
    }
    let account = super::ping::endpoint(
        cfg.registry_for(name),
        &format!("-/user/org.couchdb.user:{user}"),
    )?;
    let person = read(cfg, &account).inspect_err(|_| {
        eprintln!("mod error owner mutate Error getting user data for {user}");
    })?;
    if person["name"] != user {
        return Err("EOWNERMUTATE: unexpected registry user".into());
    }
    // Changing owners requires a fresh revision, never a cached packument.
    let data = read(cfg, url)?;
    if data["_id"] != name || data.get("name").is_some_and(|n| n != name) {
        return Err("EMANIFESTMISMATCH: unexpected package identity".into());
    }
    let mut owners = match data.get("maintainers") {
        None => Vec::new(),
        Some(Value::Array(owners)) if owners.iter().all(|o| o["name"].is_string()) => {
            owners.clone()
        }
        _ => return Err("EOWNERMUTATE: invalid owner data".into()),
    };
    let existing = owners.iter().find(|o| o["name"] == user);
    if existing.is_some() == add {
        if matches!(cfg.get("loglevel"), Some("info" | "verbose" | "silly")) {
            if let Some(owner) = existing {
                let email = owner["email"]
                    .as_str()
                    .unwrap_or("undefined")
                    .escape_default();
                eprintln!("mod info owner add Already a package owner: {user} <{email}>");
            } else {
                eprintln!("mod info owner rm Not a package owner: {user}");
            }
        }
        return Ok(());
    }
    if add {
        let mut owner = json!({"name":user});
        if let Some(email) = person["email"].as_str() {
            owner["email"] = email.into();
        }
        owners.push(owner);
    } else {
        owners.retain(|o| o["name"] != user);
        if owners.is_empty() {
            return Err(
                "EOWNERRM: Cannot remove all owners of a package. Add someone else first.".into(),
            );
        }
    }
    let rev = data["_rev"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && !matches!(*s, "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
        .ok_or("EOWNERMUTATE: invalid registry revision")?;
    if !dry {
        let mut target = url.clone();
        target
            .path_segments_mut()
            .map_err(|_| "invalid registry")?
            .extend(["-rev", rev]);
        let body = json!({"_id":name,"_rev":rev,"maintainers":owners});
        modpkg_npm_registry_fetch::put_json(
            target.as_str(),
            cfg,
            &serde_json::to_vec(&body).unwrap(),
        )
        .map_err(|e| format!("EOWNERMUTATE: Failed to update package: {e}"))?;
    }
    println!("{} {user} ({name})", if add { "+" } else { "-" });
    Ok(())
}

// Shell completion reads cached packuments and never initiates a registry
// request while the user is still editing a command.
pub(super) fn completion() -> Option<Vec<String>> {
    let (config, _) = super::config::parse_options(&["--offline".into()]).ok()?;
    if config.get("global") == Some("true") {
        return None;
    }
    let prefix = super::prefix::local_prefix().ok()?;
    let manifest = PackageJson::load(&prefix).ok()?;
    let name = manifest.content["name"].as_str()?;
    let spec = npa(name, &prefix).ok()?;
    let endpoint =
        super::ping::endpoint(config.registry_for(name), spec.escaped_name.as_deref()?).ok()?;
    let pack = modpkg_pacote::registry::packument(endpoint.as_str(), &config).ok()?;
    Some(
        pack["maintainers"]
            .as_array()?
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .map(String::from)
            .collect(),
    )
}
