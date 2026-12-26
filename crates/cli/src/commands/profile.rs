//! npm/cli lib/commands/profile.js and npm-profile's read-only get endpoint.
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
    if fields.first().map(String::as_str) != Some("get") {
        return Err("EUSAGE: mod profile get [key ...]".into());
    }
    let url = super::ping::endpoint(
        cfg.get("registry").ok_or("invalid registry")?,
        "-/npm/v1/user",
    )?;
    modpkg_npm_registry_fetch::validate_remote_url(url.as_str()).map_err(|e| e.to_string())?;
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let mut info: Value =
        serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid profile")?;
    let map = info.as_object_mut().ok_or("invalid profile")?;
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
