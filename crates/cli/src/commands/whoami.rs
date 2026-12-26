//! npm/cli lib/commands/whoami.js and token/basic paths in lib/utils/get-identity.js.
use modpkg_npm_registry_fetch::{basic_username, get_with_config, public_metadata};
use serde_json::Value;
pub fn whoami(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, rest) = super::config::parse_options(args)?;
    if !rest.is_empty() {
        return Err("EUSAGE: mod whoami".into());
    }
    let username = identity(&cfg)?;
    if json {
        println!("{}", Value::String(username));
    } else {
        println!("{username}");
    }
    Ok(())
}

pub(super) fn identity(cfg: &modpkg_config::Config) -> Result<String, String> {
    let url = super::ping::endpoint(cfg.get("registry").ok_or("Invalid registry")?, "-/whoami")?;
    let raw = url.as_str();
    let no_auth = "ENEEDAUTH: This command requires you to be logged in.";
    let username = if let Some(user) = basic_username(raw, cfg).map_err(|e| e.to_string())? {
        user
    } else {
        if public_metadata(raw, cfg).map_err(|e| e.to_string())? {
            return Err(no_auth.into());
        }
        let bytes = get_with_config(raw, cfg).map_err(|e| e.to_string())?;
        let response: Value =
            serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid identity response")?;
        response["username"].as_str().ok_or(no_auth)?.to_string()
    };
    if username.chars().any(char::is_control) {
        return Err("invalid registry username".into());
    }
    Ok(username)
}
