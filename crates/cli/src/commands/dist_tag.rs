//! Distribution tag commands from npm/cli lib/commands/dist-tag.js.
use modpkg_config::{
    Config,
    oidc::{Exchange, Identity, Options, SharedConfig},
};
use modpkg_npm_package_arg::{Kind, npa, resolve};
use modpkg_npm_registry_fetch::{delete, get_with_config, put_json};
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::{cell::RefCell, path::Path, rc::Rc};

/// CI identity resolution is supplied by the caller. Never implicitly
/// forward process credentials to a registry selected by project config.
trait IdentitySource {
    fn identity(&self) -> Identity<'_>;
    fn request(&self, audience: &str) -> Option<String>;
    fn exchange(&self, url: &str, identity: &str) -> std::io::Result<Option<String>>;
}

#[derive(Default)]
struct TagSession {
    exchange: Exchange,
}

impl TagSession {
    fn authorize(
        &mut self,
        config: &Config,
        name: &str,
        escaped: &str,
        source: &dyn IdentitySource,
    ) -> Result<SharedConfig, String> {
        let registry = config.registry_for(name);
        let mut endpoint = super::ping::endpoint(registry, "")?;
        endpoint.set_path(&format!("/-/npm/v1/oidc/token/exchange/package/{escaped}"));
        let cfg = Rc::new(RefCell::new(config.clone()));
        let opts: Options = Rc::new(RefCell::new(config.flat_at(0)));
        self.exchange.run(
            &cfg,
            &opts,
            registry,
            source.identity(),
            |audience| source.request(audience),
            |token| source.exchange(endpoint.as_str(), token),
        );
        Ok(cfg)
    }
}

fn change_for(action: Option<&str>) -> Option<bool> {
    match action {
        Some("add" | "a" | "set" | "s") => Some(true),
        Some("rm" | "r" | "del" | "d" | "remove") => Some(false),
        _ => None,
    }
}

fn usage() -> String {
    super::help::usage_error("dist-tag", "")
}

fn missing_add_spec() -> String {
    super::help::usage_error(
        "dist-tag",
        "must provide a spec with a name and version, and a tag to add",
    )
}

pub fn dist_tag(args: &[String], _json: bool) -> Result<(), String> {
    let package_args = super::workspaces::package_args(args)?;
    let (cfg, mut fields) = super::config::parse_project_if(
        &package_args,
        super::workspaces::explicit_switch(args),
        None,
        None,
        |action| change_for(action).is_none(),
    )?;
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    let action = fields.first().map(String::as_str);
    if let Some(change) = change_for(action) {
        let selection = super::workspaces::select(args)?;
        if selection.workspace_prefix.is_some() && cfg.get("loglevel") != Some("silent") {
            eprintln!("mod warn dist-tag Ignoring workspaces for specified package");
        }
        return run(&cfg, &fields[1..], Some(change));
    }
    super::config::log_discovery(&cfg);
    if matches!(action, Some("ls" | "list" | "l" | "sl")) {
        fields.remove(0);
    }
    if fields.is_empty() || matches!(fields.as_slice(),[s] if s=="."||s.starts_with(".@")) {
        if let Some(selection) = super::workspaces::select_for_package(args, &cfg)? {
            return list_workspaces(
                &cfg,
                selection.targets.into_iter().map(|(name, _)| name),
                None,
                &send,
            );
        }
    } else if super::workspaces::requested(args, &cfg)?
        && !matches!(cfg.get("loglevel"), Some("silent" | "error"))
    {
        eprintln!("mod warn dist-tag Ignoring workspaces for specified package");
    }
    let root = cfg
        .path(modpkg_config::Source::Project)
        .and_then(Path::parent)
        .unwrap_or(Path::new("."));
    run_with(&cfg, &fields, None, None, root, &send)
}
fn list_workspaces(
    cfg: &Config,
    names: impl IntoIterator<Item = Option<String>>,
    source: Option<&dyn IdentitySource>,
    transmit: &Transport<'_>,
) -> Result<(), String> {
    let mut session = TagSession::default();
    let mut result = Ok(());
    for name in names {
        let name = name.ok_or_else(usage)?;
        println!("{}:", name.escape_default());
        let identity = source.map(|provider| (&mut session, provider));
        if let Err(error) = run_with(cfg, &[name], None, identity, Path::new("."), transmit) {
            result = Err(error);
        }
    }
    result
}

fn run(cfg: &modpkg_config::Config, fields: &[String], change: Option<bool>) -> Result<(), String> {
    run_with(cfg, fields, change, None, Path::new("."), &send)
}

enum Action<'a> {
    Get,
    Put(&'a [u8]),
    Delete,
}

type Transport<'a> = dyn Fn(&str, &Config, Action<'_>) -> Result<Vec<u8>, String> + 'a;

fn send(url: &str, cfg: &Config, action: Action<'_>) -> Result<Vec<u8>, String> {
    match action {
        Action::Get => get_with_config(url, cfg).map_err(|e| e.to_string()),
        Action::Put(body) => put_json(url, cfg, body)
            .map(|_| Vec::new())
            .map_err(|e| e.to_string()),
        Action::Delete => delete(url, cfg)
            .map(|_| Vec::new())
            .map_err(|e| e.to_string()),
    }
}

fn run_with(
    cfg: &Config,
    fields: &[String],
    change: Option<bool>,
    identity: Option<(&mut TagSession, &dyn IdentitySource)>,
    root: &Path,
    transmit: &Transport<'_>,
) -> Result<(), String> {
    let dry_run = cfg.get("dry-run") == Some("true");
    let verbose = matches!(cfg.get("loglevel"), Some("verbose" | "silly"));
    let fields = if change.is_none() && matches!(fields,[s] if s=="."||s.starts_with(".@")) {
        &[]
    } else {
        fields
    };
    let pkg = match fields {
        [] if change == Some(true) => return Err(missing_add_spec()),
        [] if change.is_none() && cfg.get("global") != Some("true") => PackageJson::load(root)?
            .content["name"]
            .as_str()
            .ok_or_else(usage)?
            .to_owned(),
        [name] if change != Some(false) => name.clone(),
        [name, _] if change.is_some() => name.clone(),
        _ => return Err(usage()),
    };
    let spec = npa(&pkg, root).map_err(|e| format!("{}: {e}", e.code))?;
    if !matches!(spec.kind, Kind::Version | Kind::Tag | Kind::Range) {
        return Err(usage());
    }
    let name = spec.name.as_deref().ok_or_else(usage)?;
    let escaped = spec.escaped_name.as_deref().ok_or_else(usage)?;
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
        if add && tag.is_empty() {
            return Err(missing_add_spec());
        }
        if add && spec.kind != Kind::Version || tag.is_empty() {
            return Err(usage());
        }
        if verbose {
            if add {
                eprintln!(
                    "mod verbose dist-tag add {} to {name}@{}",
                    tag.escape_default(),
                    spec.raw_spec.escape_default()
                );
            } else {
                eprintln!(
                    "mod verbose dist-tag del {} from {name}",
                    tag.escape_default()
                );
            }
        }
        if modpkg_node_semver::valid_range(tag).is_some() {
            return Err(format!(
                "Tag name must not be a valid SemVer range: {}",
                tag.escape_default()
            ));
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
    let authorized = identity
        .map(|(session, source)| session.authorize(cfg, name, escaped, source))
        .transpose()?;
    let active = authorized.as_ref().map(|config| config.borrow());
    let cfg = active.as_deref().unwrap_or(cfg);
    let tags = fetch_tags(url.as_str(), cfg, name, transmit).inspect_err(|_| {
        if change.is_none() && cfg.get("loglevel") != Some("silent") {
            list_error(&spec);
        }
    })?;
    let mut lines = tags
        .as_object()
        .into_iter()
        .flatten()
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
                transmit(url.as_str(), cfg, Action::Put(&body))?;
            }
            println!("+{tag}: {name}@{version}");
        } else {
            let version = current.ok_or_else(|| {
                let message = format!("{tag} is not a dist-tag on {name}");
                if verbose || cfg.get("loglevel") == Some("info") {
                    eprintln!("mod info dist-tag del {message}");
                }
                message
            })?;
            if !dry_run {
                transmit(url.as_str(), cfg, Action::Delete)?;
            }
            println!("-{tag}: {name}@{version}");
        }
    } else {
        lines.sort();
        println!("{}", lines.join("\n"));
    }
    Ok(())
}

fn fetch_tags(
    url: &str,
    cfg: &Config,
    name: &str,
    transmit: &Transport<'_>,
) -> Result<Value, String> {
    let raw = transmit(url, cfg, Action::Get)?;
    let mut tags: Value =
        serde_json::from_slice(&raw).map_err(|_| "EJSONPARSE: invalid dist-tags")?;
    if let Some(map) = tags.as_object_mut() {
        map.shift_remove("_etag");
        if !map.is_empty() {
            return Ok(tags);
        }
    }
    Err(format!("No dist-tags found for {name}"))
}

// Format only registry specs, never a raw URL, config value or HTTP body.
fn list_error(spec: &modpkg_npm_package_arg::PackageSpec) {
    let Ok(value) = serde_json::to_value(spec) else {
        return;
    };
    eprintln!("mod error dist-tag ls Couldn't get dist-tag data for Result {{");
    for key in [
        "type",
        "registry",
        "where",
        "raw",
        "name",
        "escapedName",
        "scope",
        "rawSpec",
        "saveSpec",
        "fetchSpec",
        "gitRange",
        "gitCommittish",
        "gitSubdir",
        "hosted",
    ] {
        let display = match &value[key] {
            Value::String(s) => format!("'{}'", s.escape_default()),
            Value::Null if key != "saveSpec" => "undefined".into(),
            other => other.to_string(),
        };
        let end = if key == "hosted" { "" } else { "," };
        eprintln!("mod error dist-tag ls   {key}: {display}{end}");
    }
    eprintln!("mod error dist-tag ls }}");
}

#[cfg(test)]
mod exchange_tests;
