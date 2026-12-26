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
            "--no-bin-links" | "--ignore-scripts" | "--offline" if value.is_none() => "true",
            "--cache" | "--registry" | "--min-release-age" | "--before" => value
                .or_else(|| iter.next().map(String::as_str))
                .filter(|v| !v.is_empty())
                .ok_or("EUSAGE: missing value")?,
            _ => return Err(format!("EUSAGE: unsupported ci argument {arg}")),
        };
        if key == "--no-bin-links" {
            cli.insert("bin-links".into(), "false".into());
            continue;
        }
        cli.insert(key[2..].to_owned(), value.to_owned());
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
    let options = modpkg_arborist::ReifyOptions {
        ignore_scripts: cfg.get("ignore-scripts") == Some("true"),
        run_root_scripts,
        no_bin_links: cfg.get("bin-links") == Some("false"),
    };
    let extract = |node: &modpkg_arborist::Node, dest: &Path| {
        let url = node.package["resolved"]
            .as_str()
            .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
        let registry = url::Url::parse(cfg.registry_for(node.package_name()))
            .map_err(|_| Error::new("EREGISTRY", "Invalid registry"))?;
        let remote = url::Url::parse(url).map_err(|_| Error::new("ERESOLVED", &node.name))?;
        if remote.origin() != registry.origin() && cfg.get("allow-remote") != Some("all") {
            return Err(Error::new("EALLOWREMOTE", &node.name));
        }
        let sri = node.package["integrity"]
            .as_str()
            .ok_or_else(|| Error::new("EINTEGRITY", &node.name))?;
        let data = modpkg_pacote::tarball_with_config(url, sri, cfg)
            .map_err(|e| Error::new("EFETCH", format!("{}: {e}", node.name)))?;
        modpkg_pacote::extract(&data, dest).map_err(|e| Error::new("ETAR", e.to_string()))
    };
    let arb = Arborist::new(".");
    let tree = match ideal {
        Some(t) => arb.reify_tree(t, options, extract),
        None => arb.reify_with_options(options, extract),
    }
    .map_err(|e| e.to_string())?;
    println!(
        "added {} packages",
        tree.inventory.iter().count().saturating_sub(1)
    );
    Ok(())
}
