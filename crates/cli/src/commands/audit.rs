//! Bulk reporting and in-range repairs from npm/cli lib/commands/audit.js.
use modpkg_arborist::{
    Arborist,
    audit_report::{AuditOptions, AuditReport, threshold},
};
use serde_json::{Value, json};
mod fix;
mod signatures;

pub fn audit(args: &[String], json: bool) -> Result<i32, String> {
    let started = std::time::Instant::now();
    let selection = super::workspaces::select_implicit(args)?;
    let mut lock = None;
    let options = selection
        .args
        .iter()
        .filter_map(|s| match s.as_str() {
            "--no-package-lock" | "--package-lock=false" => {
                lock = Some(false);
                None
            }
            "--package-lock" | "--package-lock=true" => {
                lock = Some(true);
                None
            }
            "-g" => Some("--global".to_string()),
            _ => Some(s.clone()),
        })
        .collect::<Vec<_>>();
    let (cfg, rest) = super::config::parse_options(&options)?;
    if rest == ["signatures"] {
        return signatures::audit(&cfg, &selection, args, json);
    }
    if selection.workspace_prefix.is_some() {
        return Err("ENOTSUP: workspace advisory audit unavailable".into());
    }
    if rest == ["fix"] && !lock.unwrap_or(cfg.get("package-lock") != Some("false")) {
        return Err("EUSAGE: fix cannot be used without a package-lock".into());
    }
    let fixing = rest == ["fix"];
    let preview = cfg.get("dry-run") == Some("true");
    if !rest.is_empty() && !fixing {
        return Err(
            "EUSAGE: mod audit [fix|signatures] [--dry-run] [--json] [--audit-level level]".into(),
        );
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
        let (summary, fail) = fix::plan(
            &cfg,
            &mut tree,
            &bulk,
            &result,
            level,
            if preview {
                fix::Mode::Preview
            } else {
                fix::Mode::Apply
            },
        )?;
        let mut added = 0;
        if !preview && summary["changed"] != 0 {
            let path = "package-lock.json";
            let reference = std::fs::read(path).map_err(|e| e.to_string())?;
            let mut lock = tree.lockfile().map_err(|e| e.to_string())?;
            if lock["packages"].is_object()
                && std::path::Path::new("package.json").is_file()
                && let Some(root) = tree.root()
            {
                // Use the actual project manifest after a repair, not stale root metadata.
                lock["packages"][""] =
                    modpkg_arborist::Shrinkwrap::meta_from_node(root, Default::default())
                        .map_err(|e| e.to_string())?;
            }
            let output = modpkg_arborist::Shrinkwrap::render(&lock, &reference)
                .map_err(|e| e.to_string())?;
            let staged = super::install::stage(path, &output)?;
            if cfg.get("package-lock-only") != Some("true") {
                added = summary["change"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|row| row["to"]["path"].as_str())
                    .filter(|path| !std::path::Path::new(path).join("package.json").is_file())
                    .count();
                super::ci::reify_quiet(&cfg, Some(tree), false, true, "audit")?;
            }
            staged.persist(path).map_err(|e| e.to_string())?;
        }
        if json {
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            return Ok(i32::from(fail));
        }
        if preview {
            for change in summary["change"].as_array().unwrap() {
                println!(
                    "change {} {} => {}",
                    change["from"]["name"].as_str().unwrap().escape_default(),
                    change["from"]["version"].as_str().unwrap().escape_default(),
                    change["to"]["version"].as_str().unwrap().escape_default()
                );
            }
            println!("Dry run, {} proposed changes", summary["changed"]);
        } else {
            let changed = summary["change"].as_array().unwrap().len() - added;
            let parts = [("added", added), ("changed", changed)]
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(action, count)| {
                    format!(
                        "{action} {count} package{}",
                        if count == 1 { "" } else { "s" }
                    )
                })
                .collect::<Vec<_>>();
            let status = if parts.is_empty() {
                "up to date".into()
            } else {
                parts.join(", ")
            };
            let audited = &summary["audited"];
            println!(
                "\n{status}, and audited {audited} package{} in {}ms\n",
                if audited == 1 { "" } else { "s" },
                started.elapsed().as_millis()
            );
        }
        (summary["audit"].clone(), fail)
    } else {
        let (details, _) = fix::plan(&cfg, &mut tree, &bulk, &result, level, fix::Mode::Report)?;
        (details, fail)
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
                if item["fixAvailable"] == true && item["fixBlockedByReleaseAge"].is_null() {
                    println!("fix available via `mod audit fix`");
                } else if item["fixAvailable"] == false {
                    println!("No fix available");
                }
                for loc in item["nodes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    println!("{}", loc.escape_default());
                }
                println!();
            }
        }
        if findings.len() == 1 && !fixing {
            let item = findings.values().next().unwrap();
            println!(
                "1 {} severity vulnerability",
                item["severity"].as_str().unwrap()
            );
            if item["fixAvailable"] == true && item["fixBlockedByReleaseAge"].is_null() {
                println!("\nTo address all issues, run:\n  mod audit fix");
            }
        } else {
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
    }
    Ok(i32::from(fail))
}

fn query(cfg: &modpkg_config::Config, report: &AuditReport<'_>) -> Result<Value, String> {
    report
        .request(|payload| {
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
                .map_err(|_| "EAUDIT: Invalid registry advisory response".to_owned())
        })
        .map(|result| result.unwrap_or_else(|| json!({})))
}

// Advisory failures are nonfatal during reification. Report a count only
// after a registry response was successfully interpreted.
pub(super) fn installation(
    cfg: &modpkg_config::Config,
    tree: &modpkg_arborist::Tree,
) -> Option<Value> {
    let options = AuditOptions {
        offline: cfg.offline(),
        audit: Some(
            cfg.get("audit") == Some("true")
                && cfg.source("audit") != Some(modpkg_config::Source::Default),
        ),
        omit: cfg.get_all("omit"),
        ..Default::default()
    };
    if !options.enabled() {
        return None;
    }
    let report = AuditReport::with_options(Some(tree), options);
    let bulk = query(cfg, &report).ok()?;
    let (data, _) = report.report(&bulk, 0).ok()?;
    Some(data["metadata"].clone())
}
