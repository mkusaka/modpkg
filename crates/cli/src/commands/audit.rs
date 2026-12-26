//! Read-only bulk reporting from npm/cli lib/commands/audit.js.
use modpkg_arborist::{
    Arborist,
    audit_report::{AuditReport, threshold},
};
use serde_json::{Value, json};
mod fix;

pub fn audit(args: &[String], json: bool) -> Result<i32, String> {
    let (cfg, rest) = super::config::parse_options(args)?;
    let preview = rest == ["fix"] && cfg.get("dry-run") == Some("true");
    if !rest.is_empty() && !preview {
        return Err("EUSAGE: mod audit [fix --dry-run] [--json] [--audit-level level]".into());
    }
    if cfg.get("global") == Some("true") {
        return Err("EAUDITGLOBAL: audit does not support testing globals".into());
    }
    let level = threshold(cfg.get("audit-level").unwrap_or("info")).map_err(|e| e.to_string())?;
    let mut tree = Arborist::new(".").load_virtual().map_err(|e| {
        if e.code == "ENOLOCK" {
            "ENOLOCK: This command requires an existing lockfile.".into()
        } else {
            e.to_string()
        }
    })?;
    let report = AuditReport::new(&tree, cfg.get_all("omit"));
    let bulk = query(&cfg, &report)?;
    let (result, fail) = report.report(&bulk, level).map_err(|e| e.to_string())?;
    let (result, fail) = if preview {
        let (summary, fail) = fix::plan(&cfg, &mut tree, &bulk, &result, level)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            return Ok(i32::from(fail));
        }
        for change in summary["change"].as_array().unwrap() {
            println!(
                "change {} {} => {}",
                change["from"]["name"].as_str().unwrap().escape_default(),
                change["from"]["version"].as_str().unwrap().escape_default(),
                change["to"]["version"].as_str().unwrap().escape_default()
            );
        }
        println!("Dry run, {} proposed changes", summary["changed"]);
        (summary["audit"].clone(), fail)
    } else {
        (result, fail)
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&result).unwrap());
    } else {
        let findings = result["vulnerabilities"].as_object().unwrap();
        if !findings.is_empty() {
            println!("# mod audit report\n");
            for (name, item) in findings {
                println!(
                    "{}  {}\nSeverity: {}",
                    name.escape_default(),
                    item["range"].as_str().unwrap().escape_default(),
                    item["severity"].as_str().unwrap()
                );
                for via in item["via"].as_array().unwrap() {
                    println!(
                        "{} - {}",
                        via["title"].as_str().unwrap_or_default().escape_default(),
                        via["url"].as_str().unwrap_or_default().escape_default()
                    );
                }
                println!();
            }
        }
        println!(
            "found {} {}",
            findings.len(),
            if findings.len() == 1 {
                "vulnerability"
            } else {
                "vulnerabilities"
            }
        );
    }
    Ok(i32::from(fail))
}

fn query(cfg: &modpkg_config::Config, report: &AuditReport<'_>) -> Result<Value, String> {
    let payload = report.prepare_bulk_data();
    let bulk = if payload.is_empty() {
        json!({})
    } else {
        if cfg.offline() {
            return Err("ENOTCACHED: Cannot retrieve audit advisories in offline mode".into());
        }
        let registry = cfg
            .get("audit-registry")
            .or_else(|| cfg.get("registry"))
            .ok_or("Invalid registry")?;
        let endpoint = super::ping::endpoint(registry, "-/npm/v1/security/advisories/bulk")?;
        let body = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        let bytes = modpkg_npm_registry_fetch::post_json(endpoint.as_str(), cfg, &body)
            .map_err(|e| format!("audit endpoint returned an error: {e}"))?;
        serde_json::from_slice::<Value>(&bytes)
            .map_err(|_| "EAUDIT: Invalid registry advisory response")?
    };
    Ok(bulk)
}
