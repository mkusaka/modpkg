//! npm/cli lib/commands/profile.js and npm-profile's get and set endpoints.
use serde_json::{Value, json};

const KEYS: [&str; 8] = [
    "name",
    "email",
    "two-factor auth",
    "fullname",
    "homepage",
    "github",
    "created",
    "updated",
];
fn printable(v: &Value) -> String {
    match v {
        Value::String(s) => s.escape_default().to_string(),
        Value::Null => String::new(),
        Value::Array(a) => a.iter().map(printable).collect::<Vec<_>>().join(","),
        _ => v.to_string(),
    }
}
pub fn profile(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    let parseable = cfg.get("parseable") == Some("true");
    let (cmd, args) = fields
        .split_first()
        .ok_or("EUSAGE: mod profile get [key ...] | set <prop> <value>")?;
    let change = match cmd.as_str() {
        "get" => None,
        "set" => Some(change(args)?),
        "enable-2fa" | "enable-tfa" | "enable2fa" | "enabletfa" => {
            if args.len() > 1 {
                return Err("EUSAGE: mod profile enable-2fa [auth-and-writes|auth-only]".into());
            }
            if let Some(mode) = args
                .first()
                .filter(|mode| !matches!(mode.as_str(), "auth-and-writes" | "auth-only" | ""))
            {
                return Err(format!(
                    "Invalid two-factor authentication mode \"{}\".\nValid modes are:\n  auth-only - Require two-factor authentication only when logging in\n  auth-and-writes - Require two-factor authentication when logging in AND when publishing",
                    mode.escape_default()
                ));
            }
            if json || parseable {
                let format = if json { "JSON" } else { "parseable" };
                return Err(format!(
                    "Enabling two-factor authentication is an interactive operation and {format} output mode is not available"
                ));
            }
            return Err("ENOTSUP: interactive two-factor authentication setup unavailable".into());
        }
        "disable-2fa" | "disable-tfa" | "disable2fa" | "disabletfa" => {
            return Err(
                "ENOTSUP: interactive two-factor authentication changes unavailable".into(),
            );
        }
        other => {
            return Err(format!(
                "Unknown profile command: {}",
                other.escape_default()
            ));
        }
    };
    let url = super::ping::endpoint(
        cfg.get("registry").ok_or("invalid registry")?,
        "-/npm/v1/user",
    )?;
    modpkg_npm_registry_fetch::validate_remote_url(url.as_str()).map_err(|e| e.to_string())?;
    if change.is_some() {
        super::stage::checked_write(&cfg, &url)?;
        if cfg.interpolated("registry") || cfg.get("dry-run").is_some_and(|v| v != "false") {
            return Err("ENOTSUP: profile changes require a literal registry and cannot run in dry-run mode".into());
        }
    }
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let mut info: Value =
        serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid profile")?;
    let map = info.as_object_mut().ok_or("invalid profile")?;
    if let Some((prop, value)) = change {
        return set(map, &cfg, url.as_str(), &prop, value, json, parseable);
    }
    // Exclude secrets and recovery codes even if an alternate registry returns them.
    map.retain(|k, v| {
        KEYS.contains(&k.as_str()) && v.is_string()
            || k == "email_verified" && v.is_boolean()
            || k == "cidr_whitelist"
                && v.as_array()
                    .is_some_and(|values| values.iter().all(Value::is_string))
            || k == "tfa" && (v.is_object() || v.is_null() || v.is_boolean())
    });
    if let Some(tfa) = map.get_mut("tfa").and_then(Value::as_object_mut) {
        tfa.retain(|k, v| k == "mode" && v.is_string() || k == "pending" && v.is_boolean());
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&info).unwrap());
        return Ok(());
    }
    let tfa = if info["tfa"]["pending"] == true {
        "disabled"
    } else {
        info["tfa"]["mode"].as_str().unwrap_or("disabled")
    };
    let mut cleaned = json!({});
    for key in KEYS {
        cleaned[key] = printable(&info[key]).into();
    }
    cleaned["two-factor auth"] = tfa.escape_default().to_string().into();
    cleaned["email"] = format!(
        "{}{}",
        printable(&info["email"]),
        if info["email_verified"] == true {
            " (verified)"
        } else {
            "(unverified)"
        }
    )
    .into();
    if let Some(cidrs) = info.get("cidr_whitelist") {
        cleaned["cidr_whitelist"] = printable(cidrs).into();
    }
    if fields.len() > 1 {
        let line = fields[1..]
            .iter()
            .flat_map(|s| s.split(','))
            .filter(|k| !k.trim().is_empty())
            .map(|k| cleaned[k].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\t");
        println!("{line}");
    } else if cfg.get("parseable") == Some("true") {
        for (k, v) in info.as_object().unwrap() {
            println!(
                "{k}\t{}",
                if k == "tfa" {
                    printable(&cleaned["two-factor auth"])
                } else {
                    printable(v)
                }
            );
        }
    } else {
        for (k, v) in cleaned.as_object().unwrap() {
            println!("{k}: {}", v.as_str().unwrap_or(""));
        }
    }
    Ok(())
}

const WRITABLE: [&str; 4] = ["email", "fullname", "homepage", "github"];

fn change(args: &[String]) -> Result<(String, String), String> {
    let prop = args
        .first()
        .map(|key| key.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if prop == "password" {
        return Err(if args.len() > 1 {
            "EUSAGE: mod profile set password\nDo not include your current or new passwords on the command line.".into()
        } else {
            "ENOTSUP: interactive password changes unavailable".into()
        });
    }
    if args.len() < 2 {
        return Err("EUSAGE: mod profile set <prop> <value>".into());
    }
    if !WRITABLE.contains(&prop.as_str()) {
        return Err(format!(
            "\"{}\" is not a property we can set. Valid properties are: email, fullname, homepage, github",
            prop.escape_default()
        ));
    }
    Ok((prop, args[1..].join(" ")))
}

// npm-profile.set sends the writable fields together. Carry over only public
// properties of the expected type, never password, token or recovery data.
fn set(
    current: &serde_json::Map<String, Value>,
    cfg: &modpkg_config::Config,
    url: &str,
    prop: &str,
    value: String,
    json: bool,
    parseable: bool,
) -> Result<(), String> {
    let mut body = json!({});
    for field in WRITABLE {
        if let Some(old) = current.get(field) {
            if !old.is_string() && !old.is_null() {
                return Err("Invalid registry profile property".into());
            }
            body[field] = if old == "" { Value::Null } else { old.clone() };
        }
    }
    body[prop] = if value.is_empty() {
        Value::Null
    } else {
        value.into()
    };
    let reply = modpkg_npm_registry_fetch::post_json(url, cfg, body.to_string().as_bytes())
        .map_err(|e| e.to_string())?;
    let data: Value =
        serde_json::from_slice(&reply).map_err(|_| "EJSONPARSE: invalid profile response")?;
    let result = data
        .get(prop)
        .filter(|v| v.is_string() || v.is_null())
        .ok_or("Invalid updated profile")?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({(prop):result})).unwrap()
        );
    } else if parseable {
        println!(
            "{prop}\t{}",
            if result.is_null() {
                "null".into()
            } else {
                printable(result)
            }
        );
    } else if result.is_null() {
        println!("Set {prop}");
    } else {
        println!("Set {prop} to {}", printable(result));
    }
    Ok(())
}
