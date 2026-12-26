//! Cache inspection and content verification subset of npm/cli lib/commands/cache.js.
use modpkg_cacache::entry_index::{self, HTTP_KEY};
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub fn cache(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, rest) = super::config::parse_options(args)?;
    if let [action, specs @ ..] = rest.as_slice() {
        match action.as_str() {
            "ls" | "list" => return list(&cfg, specs, json),
            "add" if !specs.is_empty() => return add(&cfg, specs),
            _ => {}
        }
    }
    if rest != ["verify"] {
        return Err("EUSAGE: mod cache verify | ls [spec ...] | add <spec ...>".into());
    }
    let path = cfg.cache();
    let stats = modpkg_cacache::verify(&path).map_err(|e| e.to_string())?;
    if json {
        println!(
            "{}",
            json!({"verifiedContent":stats.verified_content,"keptSize":stats.kept_size,"badContentCount":stats.bad_content_count,"reclaimedCount":stats.bad_content_count,"reclaimedSize":stats.reclaimed_size})
        );
    } else {
        println!("Cache verified ({})", path.display());
        println!(
            "Content verified: {} ({} bytes)",
            stats.verified_content, stats.kept_size
        );
        if stats.bad_content_count != 0 {
            println!("Corrupted content removed: {}", stats.bad_content_count);
            println!(
                "Content garbage-collected: {} ({} bytes)",
                stats.bad_content_count, stats.reclaimed_size
            );
        }
    }
    Ok(())
}

fn visible(key: &str) -> bool {
    if key.chars().any(char::is_control)
        || key.contains("npm_")
        || key.contains("Bearer ")
        || key.contains("Basic ")
    {
        return false;
    }
    if let Some(raw) = key.strip_prefix(HTTP_KEY) {
        return url::Url::parse(raw).is_ok_and(|url| {
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        });
    }
    !key.contains("://") && !key.contains("token")
}

fn list(cfg: &Config, specs: &[String], json: bool) -> Result<(), String> {
    let path = cfg.cache();
    let entries = entry_index::ls(&path).map_err(|e| e.to_string())?;
    let mut results = BTreeSet::new();
    if specs.is_empty() {
        results.extend(entries.keys().cloned());
    }
    for raw in specs {
        let arg = npa(raw, Path::new(".")).map_err(|e| e.to_string())?;
        if !matches!(arg.kind, Kind::Version | Kind::Range) {
            return Err("EUSAGE: Cannot list cache keys for a tagged package.".into());
        }
        let name = arg.name.as_deref().ok_or("missing package name")?;
        let escaped = arg.escaped_name.as_deref().ok_or("invalid package name")?;
        let bare = name.rsplit('/').next().unwrap();
        let prefix = format!("/{name}/-/{bare}-");
        let suffix = format!("/{escaped}");
        let range = modpkg_node_semver::Range::parse(&arg.raw_spec).map_err(|e| e.to_string())?;
        let matches = |v: &str| modpkg_node_semver::SemVer::parse(v).is_ok_and(|v| range.test(&v));
        for (key, item) in &entries {
            let Some(url) = key.strip_prefix(HTTP_KEY) else {
                continue;
            };
            if let Some((_, file)) = url.rsplit_once(&prefix)
                && file.strip_suffix(".tgz").is_some_and(matches)
            {
                results.insert(key.clone());
            }
            if !url.ends_with(&suffix) {
                continue;
            }
            results.insert(key.clone());
            let Ok(data) = entry_index::read_entry(&path, item) else {
                continue;
            };
            let Ok(pkg) = serde_json::from_slice::<Value>(&data) else {
                continue;
            };
            for (v, metadata) in pkg["versions"].as_object().into_iter().flatten() {
                if matches(v)
                    && let Some(tarball) = metadata["dist"]["tarball"].as_str()
                {
                    let target = format!("{HTTP_KEY}{tarball}");
                    if entries.contains_key(&target) {
                        results.insert(target);
                    }
                }
            }
        }
    }
    results.retain(|s| visible(s));
    if json {
        println!("{}", serde_json::to_string_pretty(&results).unwrap());
    } else {
        for key in results {
            println!("{key}");
        }
    }
    Ok(())
}
fn add(cfg: &Config, specs: &[String]) -> Result<(), String> {
    for raw in specs {
        let arg = npa(raw, Path::new(".")).map_err(|e| e.to_string())?;
        if !matches!(arg.kind, Kind::Version | Kind::Range | Kind::Tag) {
            return Err("ENOTSUP: cache add requires a registry package".into());
        }
        let name = arg.name.as_deref().ok_or("missing package name")?;
        let escaped = arg.escaped_name.as_deref().ok_or("invalid package name")?;
        let pkg = modpkg_pacote::registry::manifest(cfg, name, &arg.raw_spec)?;
        let url = pkg["resolved"].as_str().ok_or("missing tarball URL")?;
        let sri = pkg["integrity"]
            .as_str()
            .ok_or("missing tarball integrity")?;
        let registry = super::ping::endpoint(cfg.registry_for(name), escaped)?;
        let remote = url::Url::parse(url).map_err(|_| "invalid tarball URL")?;
        if registry.origin() != remote.origin() {
            return Err("EALLOWREMOTE: tarball registry mismatch".into());
        }
        let bytes = modpkg_pacote::tarball_with_config(url, sri, cfg).map_err(|e| e.to_string())?;
        if modpkg_npm_registry_fetch::public_metadata(url, cfg).map_err(|e| e.to_string())? {
            let integrity = modpkg_ssri::Integrity::parse(sri).map_err(|e| e.to_string())?;
            entry_index::record(&cfg.cache(), url, &integrity, bytes.len())
                .map_err(|e| e.to_string())?;
        }
        modpkg_pacote::registry::index_packument(registry.as_str(), cfg)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
