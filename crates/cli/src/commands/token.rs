//! Read-only npm/cli lib/commands/token.js. Do not emit token material.
use super::access::{endpoint, read};
use serde_json::{Value, json};
use std::collections::HashSet;

fn public_id(key: &str, keys: &[&str]) -> Option<String> {
    if key.len() < 12 || !key.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    (6..=10)
        .map(|i| &key[..i])
        .find(|prefix| {
            keys.iter()
                .filter(|other| other.starts_with(*prefix))
                .take(2)
                .count()
                == 1
        })
        .map(String::from)
}
fn public_text<'a>(entry: &'a Value, key: &str) -> &'a str {
    let value = entry[key].as_str().unwrap_or_default();
    if value.chars().any(char::is_control)
        || value.contains("npm_")
        || value.contains("Bearer ")
        || ["key", "token"].iter().any(|k| {
            entry[*k]
                .as_str()
                .is_some_and(|secret| !secret.is_empty() && value.contains(secret))
        })
    {
        "[redacted]"
    } else {
        value
    }
}
pub fn token(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    if !fields.is_empty() && !matches!(fields.as_slice(),[cmd] if cmd=="list"||cmd=="ls") {
        return Err("EUSAGE: mod token list".into());
    }
    let base = endpoint(&cfg, "-/npm/v1/tokens")?;
    let mut page = base.clone();
    let mut seen = HashSet::new();
    let mut entries = vec![];
    loop {
        if seen.len() >= 100 || !seen.insert(page.clone()) {
            return Err("invalid registry pagination".into());
        }
        let mut data = read(&cfg, &page)?;
        entries.append(
            data["objects"]
                .as_array_mut()
                .ok_or("invalid token listing")?,
        );
        let Some(next) = data["urls"]["next"].as_str().filter(|s| !s.is_empty()) else {
            break;
        };
        let url = page.join(next).map_err(|_| "invalid registry pagination")?;
        if url.origin() != base.origin()
            || url.path() != base.path()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err("denied registry pagination URL".into());
        }
        page = url;
    }
    let keys = entries
        .iter()
        .filter_map(|entry| entry["key"].as_str())
        .collect::<Vec<_>>();
    let mut rows = vec![];
    for entry in &entries {
        if !entry.is_object() {
            return Err("invalid token listing".into());
        }
        let id = entry["key"]
            .as_str()
            .and_then(|key| public_id(key, &keys))
            .unwrap_or_else(|| "[redacted]".into());
        let name = public_text(entry, "name");
        let created = public_text(entry, "created");
        let readonly = entry["readonly"] == true;
        rows.push(json!({"id":id,"name":name,"created":created,"readonly":readonly}));
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).unwrap());
    } else {
        let parseable = cfg.get("parseable") == Some("true");
        if parseable {
            println!("id\tname\tcreated\treadonly");
        }
        for row in rows {
            let id = row["id"].as_str().unwrap();
            let name = row["name"].as_str().unwrap();
            let created = row["created"].as_str().unwrap();
            if parseable {
                println!("{id}\t{name}\t{created}\t{}", row["readonly"]);
            } else {
                println!(
                    "Token [redacted] with id {id} name {name} created {}",
                    created.chars().take(10).collect::<String>()
                );
            }
        }
    }
    Ok(())
}
