//! Cache inspection and content verification subset of npm/cli lib/commands/cache.js.
use crate::utils::exit_handler::ExitHandler;
use modpkg_cacache::entry_index::{self, HTTP_KEY};
use modpkg_config::Config;
use modpkg_npm_package_arg::{Kind, npa};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

mod npx;

fn usage(prefix: &str) -> String {
    super::help::usage_error("cache", prefix)
}

pub fn cache(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let mut parts = args.splitn(2, |arg| arg == "--");
    let options = parts.next().unwrap_or_default();
    let (cfg, mut rest) = super::config::parse_options(options)?;
    exit.configure_output(&cfg);
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    // The owner check uses effective config. Removing a cache still
    // requires a positive CLI opt-in, never a project or environment flag.
    let force = cfg.source("force") == Some(modpkg_config::Source::Cli)
        && cfg.get("force") == Some("true")
        && options
            .iter()
            .any(|arg| matches!(arg.as_str(), "--force" | "-f" | "--force=true"));
    if let Some(literals) = parts.next() {
        rest.extend_from_slice(literals);
    }
    if let [action, specs @ ..] = rest.as_slice() {
        match action.as_str() {
            "ls" => return list(&cfg, specs),
            "add" if specs.is_empty() => {
                return Err(usage("First argument to `add` is required"));
            }
            "add" => return add(&cfg, specs),
            "npx" => return npx::run(&cfg, specs, force),
            "rm" | "clean" | "clear" => return clean(&cfg, specs, force),
            "verify" | "check" => return verify(&cfg),
            _ => {}
        }
    }
    Err(usage(""))
}

fn validate_root(cfg: &Config, path: &Path) -> Result<(), String> {
    if cfg.source("cache") == Some(modpkg_config::Source::Project) {
        return Err(
            "EUSAGE: Pass --cache explicitly to remove entries in a project-configured cache"
                .into(),
        );
    }
    if path.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
        return Err("Invalid cache directory".into());
    }
    Ok(())
}
// npm/cli lib/commands/cache.js refuses a full clean without explicit force.
const CLEAN_WITHOUT_FORCE: &str = "As of npm@5, the npm cache self-heals from corruption issues by treating integrity mismatches as cache misses.
As a result, data extracted from the cache is guaranteed to be valid.
If you want to make sure everything is consistent, use `mod cache verify` instead.
Deleting the cache can only make npm go slower, and is not likely to correct any problems you may be encountering!

On the other hand, if you're debugging an issue with the installer, or race conditions that depend on the timing of writing to an empty cache, you can use `mod install --cache /tmp/empty-cache` to use a temporary cache instead of removing the actual one.

If you're sure you want to delete the entire cache, rerun this command with --force.";

fn clean(cfg: &Config, keys: &[String], force: bool) -> Result<(), String> {
    let path = cfg.cache();
    validate_root(cfg, &path)?;
    let dry = cfg.get("dry-run") == Some("true");
    if keys.is_empty() {
        if !force {
            return Err(CLEAN_WITHOUT_FORCE.into());
        }
        if dry {
            return Ok(());
        }
        return match std::fs::remove_dir_all(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other.map_err(|e| e.to_string()),
        };
    }
    for key in keys {
        let label = if visible(key) {
            key.as_str()
        } else {
            "[redacted]"
        };
        let Some(item) = entry_index::find(&path, key)
            .map_err(|e| e.to_string())?
            .filter(|item| entry_index::read_entry(&path, item).is_ok())
        else {
            if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
                eprintln!("mod warn cache Not Found: {label}");
            }
            break;
        };
        if !dry {
            let digest = modpkg_ssri::Integrity::parse(
                item["integrity"].as_str().ok_or("Invalid cache entry")?,
            )
            .map_err(|e| e.to_string())?;
            entry_index::delete_record(&path, key).map_err(|e| e.to_string())?;
            entry_index::delete(&path, key, false).map_err(|e| e.to_string())?;
            modpkg_cacache::remove_content(&path, &digest).map_err(|e| e.to_string())?;
        }
        println!("Deleted: {label}");
    }
    Ok(())
}

fn verify(cfg: &Config) -> Result<(), String> {
    let start = std::time::Instant::now();
    let path = cfg.cache();
    if path.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
        return Err("Invalid cache directory".into());
    }
    // Keep digest-only tarballs live. npm's indexed GC cannot see those objects.
    let stats = modpkg_cacache::verify(&path).map_err(|e| e.to_string())?;
    // cache.js writes standard output even with --json; only errors
    // use the JSON buffer. Keep the same index checks for both modes.
    let entries = entry_index::ls(&path).map_err(|e| e.to_string())?;
    let mut counts = modpkg_cacache::IndexStats {
        reclaimed_count: stats.bad_content_count,
        content: stats,
        ..Default::default()
    };
    for entry in entries.values() {
        if entry["integrity"]
            .as_str()
            .is_some_and(|sri| modpkg_cacache::probe(&path, sri).is_ok_and(|res| res.is_some()))
        {
            counts.total_entries += 1
        } else {
            counts.missing_content += 1
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let short = home
        .as_ref()
        .and_then(|home| path.strip_prefix(home).ok())
        .map(|p| Path::new("~").join(p))
        .unwrap_or(path);
    println!(
        "{}",
        verify_output(&short, &counts, start.elapsed().as_millis())
    );
    Ok(())
}
fn verify_output(path: &Path, counts: &modpkg_cacache::IndexStats, ms: u128) -> String {
    let stats = &counts.content;
    let mut lines = vec![
        format!("Cache verified and compressed ({})", path.display()),
        format!(
            "Content verified: {} ({} bytes)",
            stats.verified_content, stats.kept_size
        ),
    ];
    if stats.bad_content_count > 0 {
        lines.push(format!(
            "Corrupted content removed: {}",
            stats.bad_content_count
        ));
    }
    if counts.reclaimed_count > 0 {
        lines.push(format!(
            "Content garbage-collected: {} ({} bytes)",
            counts.reclaimed_count, stats.reclaimed_size
        ));
    }
    if counts.missing_content > 0 {
        lines.push(format!("Missing content: {}", counts.missing_content));
    }
    lines.push(format!("Index entries: {}", counts.total_entries));
    lines.push(format!("Finished in {}s", ms as f64 / 1000.0));
    lines.join("\n")
}

#[test]
fn cache_verify_extra_output() {
    let stats = modpkg_cacache::IndexStats {
        content: modpkg_cacache::VerifyStats {
            verified_content: 17057,
            kept_size: 1644485260,
            bad_content_count: 12345,
            reclaimed_size: 248164665,
        },
        reclaimed_count: 1144,
        missing_content: 92,
        total_entries: 20175,
        rejected_entries: 92,
    };
    assert_eq!(
        verify_output(Path::new("{PATH}"), &stats, 62783),
        "Cache verified and compressed ({PATH})\nContent verified: 17057 (1644485260 bytes)\nCorrupted content removed: 12345\nContent garbage-collected: 1144 (248164665 bytes)\nMissing content: 92\nIndex entries: 20175\nFinished in 62.783s"
    );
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

fn list(cfg: &Config, specs: &[String]) -> Result<(), String> {
    let path = cfg.cache();
    let entries = entry_index::ls(&path).map_err(|e| e.to_string())?;
    let mut results = BTreeSet::new();
    if specs.is_empty() {
        results.extend(entries.keys().cloned());
    }
    for raw in specs {
        let arg = npa(raw, Path::new(".")).map_err(super::install::argument_error)?;
        if arg.kind == Kind::Tag && !arg.raw_spec.is_empty() {
            return Err(usage("Cannot list cache keys for a tagged package."));
        }
        // npm rejects only explicit tags. A URL or path without a package
        // name cannot match a registry key. Named aliases and file requests
        // can still match their packument but not a versioned archive.
        let (Some(name), Some(escaped)) = (arg.name.as_deref(), arg.escaped_name.as_deref()) else {
            continue;
        };
        let bare = name.rsplit('/').next().unwrap();
        let prefix = format!("/{name}/-/{bare}-");
        let suffix = format!("/{escaped}");
        let range = modpkg_node_semver::Range::parse(&arg.raw_spec).ok();
        let matches = |v: &str| {
            range.as_ref().is_some_and(|range| {
                modpkg_node_semver::SemVer::parse(v).is_ok_and(|v| range.test(&v))
            })
        };
        for (key, item) in &entries {
            let Some(url) = key.strip_prefix(HTTP_KEY) else {
                continue;
            };
            // npm's searchMFH excludes a preceding /[@a-zA-Z]+. Otherwise
            // an unscoped lookup can claim another package's tarball.
            // Scoped tarballs are discovered through their packument.
            if !name.starts_with('@')
                && let Some((base, file)) = url.rsplit_once(&prefix)
                && !base.rsplit_once('/').is_some_and(|(_, part)| {
                    !part.is_empty() && part.bytes().all(|b| b == b'@' || b.is_ascii_alphabetic())
                })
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
            // json-parse-even-better-errors decodes the response as UTF-8
            // and removes one BOM. Only parsing is inside cache.js's catch.
            let text = String::from_utf8_lossy(&data);
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let Ok(pkg) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if pkg.is_null() {
                return Err("Cannot read properties of null (reading 'versions')".into());
            }
            for (v, metadata) in pkg["versions"].as_object().into_iter().flatten() {
                if !matches(v) {
                    continue;
                }
                if metadata.is_null() {
                    return Err("Cannot read properties of null (reading 'dist')".into());
                }
                let Some(tarball) = metadata["dist"].get("tarball") else {
                    continue;
                };
                let url = if tarball.is_null() {
                    std::borrow::Cow::Borrowed("null")
                } else {
                    modpkg_package_json::field_label(tarball)?
                };
                let target = format!("{HTTP_KEY}{url}");
                if entries.contains_key(&target) {
                    results.insert(target);
                }
            }
        }
    }
    let mut results: Vec<_> = results.into_iter().filter(|s| visible(s)).collect();
    results.sort_by(|a, b| modpkg_arborist::printable::compare_english(a, b));
    // npm emits standard output per key, even when --json is set.
    for key in results {
        println!("{key}");
    }
    Ok(())
}
fn add_archive(cfg: &Config, spec: &modpkg_npm_package_arg::PackageSpec) -> Result<(), String> {
    modpkg_pacote::fetcher::Fetcher::get_with_policy(spec, cfg, Some(true))?;
    let saved = spec.save_spec.as_deref().ok_or("EINVALIDFILE")?;
    let cache = cfg.cache();
    // FileFetcher validates the archive and writes the content-v2 object.
    // Only publish its npm index-v5 key after that succeeds.
    let file =
        modpkg_pacote::file::FileFetcher::open(Path::new("."), &spec.raw_spec, &cache, false)?;
    entry_index::insert(
        &cache,
        &format!("pacote:tarball:{saved}"),
        Some(&file.integrity().to_string()),
        entry_index::EntryOptions {
            size: Some(file.tarball().len() as u64),
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn add(cfg: &Config, specs: &[String]) -> Result<(), String> {
    for raw in specs {
        let arg = npa(raw, Path::new(".")).map_err(super::install::argument_error)?;
        // Like pacote, use the alias target for registry selection and cache keys.
        let arg = arg.sub_spec.as_deref().unwrap_or(&arg);
        if arg.kind == Kind::Directory {
            modpkg_pacote::fetcher::Fetcher::get_with_policy(arg, cfg, Some(true))?;
            // npm cache add passes neither a tree nor Arborist to pacote.
            // The stream fails before reading a manifest or running prepare.
            let _ = modpkg_pacote::dir::Options::default()
                .require_packlist()
                .map_err(|e| e.to_string())?;
        }
        if arg.kind == Kind::Remote {
            modpkg_pacote::remote::cache_add(cfg, arg)?;
            continue;
        }
        if arg.kind == Kind::File {
            add_archive(cfg, arg)?;
            continue;
        }
        if !matches!(arg.kind, Kind::Version | Kind::Range | Kind::Tag) {
            return Err("ENOTSUP: cache add requires a registry package, local tarball or direct tarball URL".into());
        }
        let name = arg.name.as_deref().ok_or("missing package name")?;
        let escaped = arg.escaped_name.as_deref().ok_or("invalid package name")?;
        let pkg = modpkg_pacote::registry::manifest(cfg, name, &arg.raw_spec)?;
        let url = pkg["resolved"].as_str().ok_or("missing tarball URL")?;
        let sri = pkg["integrity"]
            .as_str()
            .ok_or("missing tarball integrity")?;
        let registry = super::ping::endpoint(cfg.registry_for(name), escaped)?;
        let (url, bytes) =
            super::ci::registry_download(cfg, name, url, sri).map_err(|e| e.to_string())?;
        if modpkg_npm_registry_fetch::public_metadata(&url, cfg).map_err(|e| e.to_string())? {
            let integrity = modpkg_ssri::Integrity::parse(sri).map_err(|e| e.to_string())?;
            entry_index::record(&cfg.cache(), &url, &integrity, bytes.len())
                .map_err(|e| e.to_string())?;
        }
        modpkg_pacote::registry::index_packument(registry.as_str(), cfg)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
