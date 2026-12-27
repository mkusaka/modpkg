//! Persist only an explicit config fix, never changes from normal loading.
use super::{Config, Source, location, source_name};
use std::collections::BTreeMap;

pub(super) fn repair(cfg: &Config) -> Result<(), String> {
    if cfg.validate_auth().is_ok() {
        return Ok(());
    }
    // A project, environment override or arbitrary registry must never
    // select the destination of an unscoped user or global setting.
    let repaired = cfg
        .repair_auth("https://registry.npmjs.org/")
        .map_err(|e| e.to_string())?;
    let selected = if cfg.source("location") == Some(Source::Cli)
        || cfg.source("global") == Some(Source::Cli)
    {
        Some(location(cfg)?)
    } else {
        None
    };
    let mut plans = Vec::new();
    for source in [Source::Global, Source::User] {
        if selected.is_some_and(|s| s != source) {
            continue;
        }
        let mut changes = BTreeMap::new();
        let mut messages = Vec::new();
        let label = source_name(source);
        for key in [
            "_authtoken",
            "-authtoken",
            "_auth",
            "_authToken",
            "username",
            "_password",
            "email",
            "certfile",
            "keyfile",
        ] {
            let before = cfg.get_all_at(source, key);
            if before.is_empty() || !repaired.get_all_at(source, key).is_empty() {
                continue;
            }
            let scoped = format!("//registry.npmjs.org/:{key}");
            if before.len() != 1 || !cfg.get_all_at(source, &scoped).is_empty() {
                return Err("ERR_INVALID_AUTH: conflicting registry settings".into());
            }
            let after = repaired.get_all_at(source, &scoped);
            if matches!(key, "_authtoken" | "-authtoken") {
                messages.push(format!("`{key}` deleted from {label} config"));
            } else if after == before {
                messages.push(format!("`{key}` renamed to `{scoped}` in {label} config"));
                changes.insert(scoped, after[0].clone());
            } else {
                return Err("ERR_INVALID_AUTH: incomplete or conflicting registry settings".into());
            }
            changes.insert(key.to_owned(), String::new());
        }
        if !changes.is_empty() {
            plans.push((source, changes, messages));
        }
    }
    for (source, changes, messages) in plans {
        cfg.save(source, &changes).map_err(|e| e.to_string())?;
        for message in messages {
            println!("{message}");
        }
    }
    Ok(())
}
