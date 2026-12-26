//! Environment, permission, tool version and registry checks from npm doctor.
use serde_json::json;
use std::{path::Path, process::Command};
pub fn doctor(args: &[String], json_output: bool) -> Result<(), String> {
    let (cfg, groups) = super::config::parse_options(args)?;
    if groups.iter().any(|g| {
        !matches!(
            g.as_str(),
            "versions"
                | "environment"
                | "connection"
                | "ping"
                | "registry"
                | "permissions"
                | "cache"
        )
    }) {
        return Err("EUSAGE: unknown doctor check group".into());
    }
    let selected = |s: &str| groups.is_empty() || groups.iter().any(|g| g == s);
    let mut checks = Vec::new();
    let mut failed = false;
    let mut record = |label: &str, result: Result<String, String>| {
        let ok = result.is_ok();
        failed |= !ok;
        let text = result.unwrap_or_else(|e| e);
        if !json_output {
            println!("{label}: {} {text}", if ok { "ok" } else { "failed" });
        }
        checks.push(json!({"check":label,"ok":ok,"message":text}));
    };
    if selected("versions") {
        record("mod", Ok(env!("CARGO_PKG_VERSION").into()));
    }
    for (group, tool) in [("versions", "node"), ("environment", "git")] {
        if selected(group) {
            let value = Command::new(tool)
                .arg("--version")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .ok_or_else(|| format!("Cannot run {tool} --version"));
            record(tool, value);
        }
    }
    if selected("registry") || selected("ping") || selected("connection") {
        let url = super::ping::endpoint(cfg.get("registry").ok_or("Missing registry")?, "-/ping")?;
        if selected("registry") {
            record("registry", Ok(url.origin().ascii_serialization()));
        }
        if !cfg.offline() {
            record(
                "connection",
                modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
                    .map(|_| "PONG".to_string())
                    .map_err(|e| e.to_string()),
            );
        } else if groups.iter().any(|s| s == "connection" || s == "ping") {
            record("connection", Err("offline".into()));
        }
    }
    let readable = |p: &Path| match p.read_dir() {
        Ok(_) => Ok("readable".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("not created yet".into()),
        Err(e) => Err(e.to_string()),
    };
    if selected("permissions") || selected("cache") {
        record("cache", readable(&cfg.cache()));
    }
    if selected("permissions") {
        record(
            "local modules",
            readable(&super::prefix::local_prefix()?.join("node_modules")),
        );
    }
    if json_output {
        println!("{}", json!(checks));
    }
    if failed {
        return Err("Some checks failed".into());
    }
    Ok(())
}
