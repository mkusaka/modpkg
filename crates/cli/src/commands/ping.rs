//! npm/cli lib/commands/ping.js and lib/utils/ping.js.
pub(super) use modpkg_npm_registry_fetch::endpoint;
use serde_json::{Value, json};
use std::io::{self, IsTerminal};
use std::time::Instant;

fn registry_args(args: &[String]) -> Result<Vec<String>, String> {
    // Ping.exec() and Whoami.exec() ignore operands. A literal argument
    // after the option terminator must never select another registry.
    let end = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    super::workspaces::unscoped_args(&args[..end])
}

pub(super) fn registry_options(args: &[String]) -> Result<modpkg_config::Config, String> {
    let options = registry_args(args)?;
    let (cfg, _) = super::config::parse_options(&options)?;
    Ok(cfg)
}

pub fn ping(args: &[String], exit_json: &mut bool) -> Result<(), String> {
    let options = registry_args(args)?;
    let (cfg, _) = super::config::parse_registry_read(&options, args, "ping")?;
    super::config::log_discovery(&cfg);
    *exit_json = cfg.get("json") == Some("true");
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    let reg = cfg.get("registry").ok_or("Invalid registry")?;
    let url = endpoint(reg, "-/ping")?;
    let clean_registry = modpkg_cli::error_message::redact(reg);
    let mut display = modpkg_cli::display::Display::new(io::stdout(), io::stderr());
    display
        .load(
            "mod",
            cfg.get("loglevel").unwrap_or("notice"),
            cfg.color_for_tty(io::stderr().is_terminal()),
        )
        .map_err(|err| err.to_string())?;
    display
        .log("notice", "PING", &clean_registry)
        .map_err(|err| err.to_string())?;
    let start = Instant::now();
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let details = serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| json!({}));
    let time = start.elapsed().as_millis();
    display
        .log("notice", "PONG", &format!("{time}ms"))
        .map_err(|err| err.to_string())?;
    if *exit_json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"registry":clean_registry,"time":time,"details":details})
            )
            .unwrap()
        );
    } else if details.as_object().is_some_and(|m| !m.is_empty())
        || details.as_array().is_some_and(|a| !a.is_empty())
        || details.as_str().is_some_and(|s| !s.is_empty())
    {
        display
            .log(
                "notice",
                "PONG",
                &serde_json::to_string_pretty(&details).unwrap(),
            )
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}
