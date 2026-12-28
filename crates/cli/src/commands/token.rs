//! npm/cli lib/commands/token.js. Listing never emits token material.
mod create;
use super::access::{endpoint, read};
use serde_json::{Value, json};
use std::collections::HashSet;

fn public_id(key: &str, keys: &[&str]) -> Option<String> {
    if key.len() < 8 || !key.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    (6..=10.min(key.len() - 1))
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
    if args.first().is_some_and(|s| s == "create") {
        validate_create(&args[1..])?;
        return create::execute(&args[1..], json);
    }
    let (cfg, fields, _) = super::access::membership_options(args)?;
    let (command, ids) = fields
        .split_first()
        .map_or(("list", &[][..]), |(cmd, ids)| (cmd.as_str(), ids));
    let revoke = match command {
        "list" | "ls" if ids.is_empty() => false,
        "rm" | "delete" | "revoke" | "remove" => {
            if ids.is_empty() {
                return Err("EUSAGE: `<tokenKey>` argument is required.".into());
            }
            if ids.iter().any(|id| {
                id.is_empty()
                    || id.len() > 128
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                    || (!id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                        && cfg.source("registry") != Some(modpkg_config::Source::Cli))
            }) {
                return Err(
                    "Unknown token id. Supply the public ID shown by mod token list.".into(),
                );
            }
            true
        }
        "create" => return Err("EUSAGE: mod token create --name <name> --registry <url>".into()),
        _ => {
            return Err(format!(
                "EUSAGE: {}",
                unknown(command, "is not a recognized subcommand.")
            ));
        }
    };
    let base = endpoint(&cfg, "-/npm/v1/tokens")?;
    if revoke {
        super::deprecate::check_registry(&cfg, &base)?;
    }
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
    if revoke {
        // Reject a malformed response before using a token value as a
        // record identifier in a request path or a completion report.
        if entries
            .iter()
            .filter_map(|e| e["token"].as_str())
            .any(|value| keys.contains(&value))
        {
            return Err("invalid token listing".into());
        }
        let resolved = ids
            .iter()
            .map(|id| resolve_record(id, &entries, &keys))
            .collect::<Result<Vec<_>, _>>()?;
        return revoke_ids(&cfg, &keys, &resolved, json);
    }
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
        // Preserve the npm output columns, without echoing credentials,
        // private network ranges or arbitrary registry fields.
        let mut row = json!({
            "key":"[redacted]", "token":"[redacted]", "id":id, "name":name,
            "created":created, "readonly":readonly, "cidr_whitelist":null
        });
        if entry["cidr_whitelist"].is_array() {
            row["cidr_whitelist"] = json!(["[redacted]"]);
        }
        if entry["updated"].is_string() {
            row["updated"] = public_text(entry, "updated").into();
        }
        rows.push(row);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).unwrap());
    } else {
        let parseable = cfg.get("parseable") == Some("true");
        if parseable {
            println!("key\ttoken\tid\tname\tcreated\treadonly\tCIDR whitelist");
        }
        for row in rows {
            let id = row["id"].as_str().unwrap();
            let name = row["name"].as_str().unwrap();
            let created = row["created"].as_str().unwrap();
            let whitelist = row["cidr_whitelist"][0].as_str().unwrap_or_default();
            if parseable {
                println!(
                    "[redacted]\t[redacted]\t{id}\t{name}\t{created}\t{}\t{whitelist}",
                    row["readonly"]
                );
            } else {
                println!(
                    "Token [redacted]… with id {id} name {name} created {}",
                    created.chars().take(10).collect::<String>()
                );
                if !whitelist.is_empty() {
                    println!("with IP whitelist: {whitelist}");
                }
                println!();
            }
        }
    }
    Ok(())
}

pub(super) fn unknown(word: &str, suffix: &str) -> String {
    let public = if word.len() <= 12 && word.chars().all(|c| c.is_ascii_lowercase()) {
        word
    } else {
        "[redacted]"
    };
    format!("{public} {suffix}")
}

// npm accepts a token value as well as a key prefix. Match it locally and
// send only the record key. Never place the supplied value in a request URL.
fn resolve_record(id: &str, entries: &[Value], keys: &[&str]) -> Result<String, String> {
    let mut matching = entries.iter().filter(|e| e["token"].as_str() == Some(id));
    let Some(record) = matching.next() else {
        return Ok(id.to_owned());
    };
    if id.len() < 6 || matching.next().is_some() || keys.iter().any(|key| key.starts_with(id)) {
        return Err("Ambiguous token value".into());
    }
    let key = record["key"].as_str().ok_or("Invalid token id")?;
    if key.contains(id) || public_id(key, keys).is_none() {
        return Err("Invalid token id".into());
    }
    Ok(key.to_owned())
}

fn revoke_ids(
    cfg: &modpkg_config::Config,
    keys: &[&str],
    ids: &[String],
    json: bool,
) -> Result<(), String> {
    // Resolve the entire batch before sending any destructive request.
    // Value selectors have already been translated to record keys.
    let mut selected = HashSet::new();
    let mut targets = vec![];
    let mut output = vec![];
    let dry = cfg.get("dry-run") == Some("true");
    for id in ids {
        let mut matches = keys.iter().copied().filter(|key| key.starts_with(id));
        let key = matches.next().ok_or("Unknown token id.")?;
        if matches.next().is_some() {
            if id.len() <= 10 {
                return Err(format!(
                    "Token ID \"{id}\" was ambiguous, a new token may have been created since you last ran `npm token list`."
                ));
            }
            return Err("Token ID was ambiguous".into());
        }
        if id.len() < 6 || !selected.insert(key) {
            return Err("Invalid or duplicate token id".into());
        }
        // The key identifies the registry record, distinct from the token.
        // Only report full IDs once every deletion succeeds. Never echo a
        // credential or expose an active key in a preview or listing.
        let prefix = public_id(key, keys).ok_or("Invalid token id")?;
        output.push(if dry { prefix } else { key.to_owned() });
        let url = endpoint(cfg, &format!("-/npm/v1/tokens/token/{key}"))?;
        super::deprecate::check_registry(cfg, &url)?;
        targets.push(url);
    }
    if !dry {
        for url in targets {
            modpkg_npm_registry_fetch::delete(url.as_str(), cfg)
                .map_err(|_| "Token revocation failed")?;
        }
    }
    if json {
        println!("{}", json!(output));
    } else if cfg.get("parseable") == Some("true") {
        println!("{}", output.join("\t"));
    } else {
        let verb = if dry { "Would remove" } else { "Removed" };
        let count = output.len();
        let suffix = if count == 1 { "" } else { "s" };
        println!("{verb} {count} token{suffix}");
    }
    Ok(())
}

// Validate the CIDR list before prompting or making a request.
fn validate_create(args: &[String]) -> Result<(), String> {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let value = if arg == "--cidr" {
            it.next()
                .map(String::as_str)
                .ok_or("EINVALIDCIDR: missing CIDR")?
        } else if let Some(cidr) = arg.strip_prefix("--cidr=") {
            cidr
        } else {
            continue;
        };
        for cidr in value.split(',').map(str::trim) {
            if let Some((ip, mask)) = cidr.split_once('/')
                && let Ok(ip) = ip.parse::<std::net::IpAddr>()
                && let Ok(mask) = mask.parse::<u8>()
            {
                if ip.is_ipv6() && mask <= 128 {
                    return Err(format!(
                        "EINVALIDCIDR: CIDR whitelist can only contain IPv4 addresses, {ip}/{mask} is IPv6"
                    ));
                }
                if ip.is_ipv4() && mask <= 32 {
                    continue;
                }
            }
            let public = if cidr.len() <= 32
                && cidr
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ":./".contains(c))
            {
                cidr
            } else {
                "[redacted]"
            };
            return Err(format!(
                "EINVALIDCIDR: CIDR whitelist contains invalid CIDR entry: {public}"
            ));
        }
    }
    Ok(())
}
