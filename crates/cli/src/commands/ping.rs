//! npm/cli lib/commands/ping.js and lib/utils/ping.js.
use serde_json::{Value, json};
use std::time::Instant;
use url::Url;

pub(super) fn endpoint(registry: &str, path: &str) -> Result<Url, String> {
    let mut url = Url::parse(registry).map_err(|_| "Invalid registry URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Invalid registry URL".into());
    }
    url.set_path(&format!("{}/{}", url.path().trim_end_matches('/'), path));
    Ok(url)
}
pub fn ping(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, rest) = super::config::parse_options(args)?;
    if !rest.is_empty() {
        return Err("EUSAGE: mod ping".into());
    }
    let reg = cfg.get("registry").ok_or("Invalid registry")?;
    let url = endpoint(reg, "-/ping")?;
    eprintln!("mod notice PING {reg}");
    let start = Instant::now();
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let details = serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| json!({}));
    let time = start.elapsed().as_millis();
    eprintln!("mod notice PONG {time}ms");
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"registry":reg,"time":time,"details":details}))
                .unwrap()
        );
    } else if details.as_object().is_some_and(|m| !m.is_empty()) {
        eprintln!(
            "mod notice PONG {}",
            serde_json::to_string_pretty(&details).unwrap()
        );
    }
    Ok(())
}
