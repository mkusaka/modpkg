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
    if cmd == "set" && matches!(args, [name] if name.trim().eq_ignore_ascii_case("password")) {
        return password::execute(&cfg, json, parseable);
    }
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
            let mode = args
                .first()
                .map(String::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or("auth-and-writes");
            return check_tfa(&cfg, Some(mode), false, false);
        }
        "disable-2fa" | "disable-tfa" | "disable2fa" | "disabletfa" => {
            if !args.is_empty() {
                return Err("EUSAGE: mod profile disable-2fa".into());
            }
            return check_tfa(&cfg, None, json, parseable);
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
        return Err("EUSAGE: mod profile set password\nDo not include your current or new passwords on the command line.".into());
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

mod password;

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
    let mut body = writable_fields(current)?;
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
    format_change(prop, result, json, parseable);
    Ok(())
}

fn writable_fields(current: &serde_json::Map<String, Value>) -> Result<Value, String> {
    let mut body = json!({});
    for field in WRITABLE {
        if let Some(old) = current.get(field) {
            if !old.is_string() && !old.is_null() {
                return Err("Invalid registry profile property".into());
            }
            body[field] = if old == "" { Value::Null } else { old.clone() };
        }
    }
    Ok(body)
}

fn format_change(prop: &str, result: &Value, json: bool, parseable: bool) {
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
}

mod two_factor;

fn check_tfa(
    cfg: &modpkg_config::Config,
    mode: Option<&str>,
    json: bool,
    parseable: bool,
) -> Result<(), String> {
    let message = tfa_status(cfg, mode, modpkg_npm_registry_fetch::get_with_config)?;
    match message {
        Status::Done(text) => println!("{text}"),
        Status::Change(url, pending) => {
            let text = two_factor::execute(cfg, &url, mode, pending)?;
            if mode.is_none() && json {
                println!("{{\"tfa\":false}}");
            } else if mode.is_none() && parseable {
                println!("tfa\tfalse");
            } else {
                println!("{text}");
            }
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Status {
    Done(String),
    Change(url::Url, bool),
}

fn tfa_status(
    cfg: &modpkg_config::Config,
    mode: Option<&str>,
    fetch: impl FnOnce(&str, &modpkg_config::Config) -> std::io::Result<Vec<u8>>,
) -> Result<Status, String> {
    let registry = cfg.get("registry").ok_or("invalid registry")?;
    let url = super::ping::endpoint(registry, "-/npm/v1/user")?;
    modpkg_npm_registry_fetch::validate_remote_url(url.as_str()).map_err(|e| e.to_string())?;
    if modpkg_npm_registry_fetch::public_metadata(url.as_str(), cfg).map_err(|e| e.to_string())? {
        let action = if mode.is_some() { "enable" } else { "disable" };
        return Err(format!(
            "You need to be logged in to registry {}/ in order to {action} 2fa",
            url.origin().ascii_serialization()
        ));
    }
    let unsupported = "ENOTSUP: interactive two-factor authentication changes unavailable";
    if cfg.source("registry") != Some(modpkg_config::Source::Cli)
        || cfg.interpolated("registry")
        || cfg.get("dry-run").is_some_and(|value| value != "false")
    {
        return Err(unsupported.into());
    }
    super::stage::checked_write(cfg, &url)?;
    let bytes = fetch(url.as_str(), cfg).map_err(|e| e.to_string())?;
    let profile: Value =
        serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid profile")?;
    if !profile.is_object() || profile.get("error").is_some() {
        return Err("Invalid profile response".into());
    }
    let tfa = &profile["tfa"];
    let disabled = tfa.is_null() || tfa.as_bool() == Some(false) || tfa["pending"] == true;
    match mode {
        None if disabled => Ok(Status::Done(
            "Two factor authentication not enabled.".into(),
        )),
        Some(name) if !disabled && tfa["mode"] == name => Ok(Status::Done(format!(
            "Two factor authentication is already enabled and set to {name}"
        ))),
        _ if disabled || tfa["mode"].is_string() => Ok(Status::Change(url, tfa["pending"] == true)),
        _ => Err("Invalid profile response".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_config::Config;

    fn config(authenticated: bool) -> Config {
        let root = tempfile::tempdir().unwrap();
        let env = [
            ("HOME".into(), root.path().display().to_string()),
            ("PREFIX".into(), root.path().display().to_string()),
        ]
        .into();
        let mut cli = std::collections::BTreeMap::new();
        cli.insert("registry".into(), "https://registry.npmjs.org/".into());
        if authenticated {
            cli.insert("registry".into(), "https://registry.invalid/".into());
            cli.insert("//registry.invalid/:_authToken".into(), "test-only".into());
        }
        Config::load_from(root.path(), &env, &cli, None).unwrap()
    }

    #[test]
    fn missing_auth() {
        let error = tfa_status(&config(false), Some("auth-only"), |_, _| {
            panic!("anonymous setup must not send a request")
        })
        .unwrap_err();
        assert_eq!(
            error,
            "You need to be logged in to registry https://registry.npmjs.org/ in order to enable 2fa"
        );
    }

    #[test]
    fn not_enabled() {
        for tfa in [Value::Null, json!({"pending":true}), json!(false)] {
            let message = tfa_status(&config(true), None, |url, _| {
                assert_eq!(url, "https://registry.invalid/-/npm/v1/user");
                Ok(json!({"name":"foo","tfa":tfa}).to_string().into_bytes())
            })
            .unwrap();
            assert_eq!(
                message,
                Status::Done("Two factor authentication not enabled.".into())
            );
        }
    }

    #[test]
    fn active_mode_never_changes() {
        let profile = br#"{"tfa":{"mode":"auth-only","pending":false}}"#;
        let cfg = config(true);
        let message = tfa_status(&cfg, Some("auth-only"), |_, _| Ok(profile.to_vec())).unwrap();
        assert_eq!(
            message,
            Status::Done(
                "Two factor authentication is already enabled and set to auth-only".into()
            )
        );
        for mode in [None, Some("auth-and-writes")] {
            let status = tfa_status(&cfg, mode, |_, _| Ok(profile.to_vec())).unwrap();
            assert!(matches!(status, Status::Change(_, false)));
        }
    }
}
