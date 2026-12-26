//! Initial frozen install path for npm/cli lib/commands/ci.js.
use modpkg_arborist::{Arborist, Error};
use std::{collections::BTreeMap, path::Path};
pub fn ci(args: &[String]) -> Result<(), String> {
    let mut cli = BTreeMap::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let value = match key {
            "--offline" if value.is_none() => "true",
            "--cache" | "--registry" => value
                .or_else(|| iter.next().map(String::as_str))
                .filter(|v| !v.is_empty())
                .ok_or("EUSAGE: missing value")?,
            _ => return Err(format!("EUSAGE: unsupported ci argument {arg}")),
        };
        cli.insert(key[2..].to_owned(), value.to_owned());
    }
    let cfg =
        modpkg_config::Config::load_with_cli(Path::new("."), &cli).map_err(|e| e.to_string())?;
    let cache = cfg.cache();
    let offline = cfg.offline();
    let tree = Arborist::new(".")
        .reify(|node, dest| {
            let url = node.package["resolved"]
                .as_str()
                .ok_or_else(|| Error::new("ERESOLVED", &node.name))?;
            let registry = url::Url::parse(cfg.registry_for(&node.name))
                .map_err(|_| Error::new("EREGISTRY", "Invalid registry"))?;
            let remote = url::Url::parse(url).map_err(|_| Error::new("ERESOLVED", &node.name))?;
            if remote.origin() != registry.origin() && cfg.get("allow-remote") != Some("all") {
                return Err(Error::new("EALLOWREMOTE", &node.name));
            }
            let sri = node.package["integrity"]
                .as_str()
                .ok_or_else(|| Error::new("EINTEGRITY", &node.name))?;
            let data = modpkg_pacote::tarball(url, sri, &cache, offline)
                .map_err(|e| Error::new("EFETCH", format!("{}: {e}", node.name)))?;
            modpkg_pacote::extract(&data, dest).map_err(|e| Error::new("ETAR", e.to_string()))
        })
        .map_err(|e| e.to_string())?;
    println!(
        "added {} packages",
        tree.inventory.iter().count().saturating_sub(1)
    );
    Ok(())
}
