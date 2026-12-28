//! npm/cli lib/commands/ping.js and lib/utils/ping.js.
pub(super) use modpkg_npm_registry_fetch::endpoint;
use serde_json::{Value, json};
use std::time::Instant;

pub(super) fn registry_options(args: &[String]) -> Result<modpkg_config::Config, String> {
    // Ping.exec() and Whoami.exec() ignore operands. A literal argument
    // after the option terminator must never select another registry.
    let end = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let options = super::workspaces::unscoped_args(&args[..end])?;
    let (cfg, _) = super::config::parse_options(&options)?;
    Ok(cfg)
}

pub fn ping(args: &[String], json: bool) -> Result<(), String> {
    let cfg = registry_options(args)?;
    let reg = cfg.get("registry").ok_or("Invalid registry")?;
    let url = endpoint(reg, "-/ping")?;
    let notices = !matches!(cfg.get("loglevel"), Some("silent" | "error" | "warn"));
    if notices {
        eprintln!("mod notice PING {reg}");
    }
    let start = Instant::now();
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let details = serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| json!({}));
    let time = start.elapsed().as_millis();
    if notices {
        eprintln!("mod notice PONG {time}ms");
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"registry":reg,"time":time,"details":details}))
                .unwrap()
        );
    } else if notices
        && (details.as_object().is_some_and(|m| !m.is_empty())
            || details.as_array().is_some_and(|a| !a.is_empty())
            || details.as_str().is_some_and(|s| !s.is_empty()))
    {
        for line in serde_json::to_string_pretty(&details).unwrap().lines() {
            eprintln!("mod notice PONG {line}");
        }
    }
    Ok(())
}
