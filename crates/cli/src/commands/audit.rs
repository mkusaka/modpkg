//! Bulk reporting and in-range repairs from npm/cli lib/commands/audit.js.
use modpkg_arborist::{
    Arborist,
    audit_report::{AuditReport, threshold},
};
use serde_json::{Value, json};
mod fix;

pub fn audit(args: &[String], json: bool) -> Result<i32, String> {
    let (cfg, rest) = super::config::parse_options(args)?;
    let fixing = rest == ["fix"];
    let preview = cfg.get("dry-run") == Some("true");
    if !rest.is_empty() && !fixing {
        return Err("EUSAGE: mod audit [fix] [--dry-run] [--json] [--audit-level level]".into());
    }
    if cfg.get("global") == Some("true") {
        return Err("EAUDITGLOBAL: audit does not support testing globals".into());
    }
    let level = threshold(cfg.get("audit-level").unwrap_or("info")).map_err(|e| e.to_string())?;
    let arborist = Arborist::new(".");
    let mut tree = if fixing && !preview {
        arborist.load_virtual_for_install()
    } else {
        arborist.load_virtual()
    }
    .map_err(|e| {
        if e.code == "ENOLOCK" {
            "ENOLOCK: This command requires an existing lockfile.".into()
        } else {
            e.to_string()
        }
    })?;
    let report = AuditReport::new(&tree, cfg.get_all("omit"));
    let bulk = query(&cfg, &report)?;
    let (result, fail) = report.report(&bulk, level).map_err(|e| e.to_string())?;
    let (result, fail) = if fixing {
        let (summary, fail) = fix::plan(&cfg, &mut tree, &bulk, &result, level, !preview)?;
        if !preview && summary["changed"] != 0 {
            let path = "package-lock.json";
            let reference = std::fs::read(path).map_err(|e| e.to_string())?;
            let lock = tree.lockfile().map_err(|e| e.to_string())?;
            let output = modpkg_arborist::Shrinkwrap::render(&lock, &reference)
                .map_err(|e| e.to_string())?;
            let staged = super::install::stage(path, &output)?;
            if cfg.get("package-lock-only") != Some("true") {
                super::ci::reify_quiet(&cfg, Some(tree), false, true, "audit")?;
            }
            staged.persist(path).map_err(|e| e.to_string())?;
        }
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
        if preview {
            println!("Dry run, {} proposed changes", summary["changed"]);
        } else {
            println!("changed {} packages", summary["changed"]);
        }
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

// Advisory failures are nonfatal during reification. Report a count only
// after a registry response was successfully interpreted.
pub(super) fn installation(
    cfg: &modpkg_config::Config,
    tree: &modpkg_arborist::Tree,
) -> Option<Value> {
    if cfg.offline()
        || cfg.get("audit") != Some("true")
        || cfg.source("audit") == Some(modpkg_config::Source::Default)
    {
        return None;
    }
    let report = AuditReport::new(tree, cfg.get_all("omit"));
    let bulk = query(cfg, &report).ok()?;
    let (data, _) = report.report(&bulk, 0).ok()?;
    Some(data["metadata"].clone())
}
