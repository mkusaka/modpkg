//! Initial frozen install path for npm/cli lib/commands/ci.js.
use modpkg_arborist::{Arborist, Error};
use std::{collections::BTreeMap, path::Path};
pub fn config(args: &[String]) -> Result<modpkg_config::Config, String> {
    let mut cli = BTreeMap::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let value = match key {
            "--strict-allow-scripts" | "--no-bin-links" | "--ignore-scripts" | "--offline"
                if value.is_none() =>
            {
                "true"
            }
            "--omit" | "--include" | "--cache" | "--registry" | "--min-release-age"
            | "--before" => value
                .or_else(|| iter.next().map(String::as_str))
                .filter(|v| !v.is_empty())
                .ok_or("EUSAGE: missing value")?,
            _ => return Err(format!("EUSAGE: unsupported ci argument {arg}")),
        };
        if key == "--no-bin-links" {
            cli.insert("bin-links".into(), "false".into());
            continue;
        }
        let key = &key[2..];
        if matches!(key, "omit" | "include") {
            if !matches!(value, "dev" | "optional" | "peer" | "prod") {
                return Err(format!("Invalid dependency type: {value}"));
            }
            let list = cli.entry(key.to_string()).or_insert_with(String::new);
            if !list.is_empty() {
                list.push(',')
            }
            list.push_str(value);
        } else {
            cli.insert(key.to_owned(), value.to_owned());
        }
    }
    let cfg =
        modpkg_config::Config::load_with_cli(Path::new("."), &cli).map_err(|e| e.to_string())?;
    Ok(cfg)
}
pub fn ci(args: &[String]) -> Result<(), String> {
    let cfg = config(args)?;
    reify(&cfg, None, true)
}
pub fn reify(
    cfg: &modpkg_config::Config,
    ideal: Option<modpkg_arborist::Tree>,
    run_root_scripts: bool,
) -> Result<(), String> {
    reify_quiet(cfg, ideal, run_root_scripts, false)
}
pub fn reify_quiet(
    cfg: &modpkg_config::Config,
    ideal: Option<modpkg_arborist::Tree>,
    run_root_scripts: bool,
    quiet: bool,
) -> Result<(), String> {
    let options = options(cfg, run_root_scripts);
    let extract = |node: &modpkg_arborist::Node, dest: &Path| {
        let url = node.package["resolved"]
            .as_str()
            .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
        let sri = node.package["integrity"]
            .as_str()
            .ok_or_else(|| Error::new("EINTEGRITY", &node.name))?;
        let data = if url.starts_with("file:") {
            modpkg_pacote::file::tarball(Path::new("."), url, sri)
        } else {
            let registry = url::Url::parse(cfg.registry_for(node.package_name()))
                .map_err(|_| Error::new("EREGISTRY", "Invalid registry"))?;
            let remote = url::Url::parse(url).map_err(|_| Error::new("ERESOLVED", &node.name))?;
            if remote.origin() != registry.origin() && cfg.get("allow-remote") != Some("all") {
                return Err(Error::new("EALLOWREMOTE", &node.name));
            }
            modpkg_pacote::tarball_with_config(url, sri, cfg)
        }
        .map_err(|e| Error::new("EFETCH", format!("{}: {e}", node.name)))?;
        modpkg_pacote::extract(&data, dest).map_err(|e| Error::new("ETAR", e.to_string()))
    };
    let arb = Arborist::new(".");
    let tree = match ideal {
        Some(t) => arb.reify_tree(t, options, extract),
        None => arb.reify_with_options(options, extract),
    }
    .map_err(|e| e.to_string())?;
    let count = tree
        .inventory
        .iter()
        .filter(|(location, _)| location.starts_with("node_modules/"))
        .count();
    if !quiet {
        println!("added {count} package{}", if count == 1 { "" } else { "s" });
    }
    Ok(())
}

pub fn options(
    cfg: &modpkg_config::Config,
    run_root_scripts: bool,
) -> modpkg_arborist::ReifyOptions {
    let contains = |key: &str, kind: &str| {
        cfg.get_all(key)
            .iter()
            .flat_map(|s| s.split(','))
            .any(|k| k.trim() == kind)
    };
    let production = std::env::var("NODE_ENV").is_ok_and(|s| s == "production");
    let omit = |kind: &str| {
        (contains("omit", kind) || (kind == "dev" && production && cfg.get_all("omit").is_empty()))
            && !contains("include", kind)
    };
    modpkg_arborist::ReifyOptions {
        strict_allow_scripts: cfg.get("strict-allow-scripts") == Some("true"),
        omit: modpkg_arborist::Flags {
            dev: omit("dev"),
            peer: omit("peer"),
            optional: omit("optional"),
            ..Default::default()
        },
        ignore_scripts: cfg.get("ignore-scripts") == Some("true"),
        run_root_scripts,
        no_bin_links: cfg.get("bin-links") == Some("false"),
    }
}
