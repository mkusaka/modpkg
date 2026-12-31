//! Bulk reporting and in-range repairs from npm/cli lib/commands/audit.js.
use crate::utils::exit_handler::ExitHandler;
use modpkg_arborist::{
    Arborist,
    audit_report::{AuditOptions, AuditReport, threshold},
};
use serde_json::{Value, json};
use std::io::IsTerminal;
mod fix;
mod signatures;
mod transitive;

/// Return only the Sigstore trust data authenticated by TUF.
#[cfg(feature = "sigstore-tuf")]
#[allow(dead_code)]
pub(crate) fn sigstore_trusted_root(offline: bool) -> Result<Vec<u8>, String> {
    signatures::trusted_root(offline)
}

pub fn audit(args: &[String], exit: &mut ExitHandler) -> Result<i32, String> {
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
            #[cfg(feature = "sigstore-tuf")]
            arg if arg.starts_with("--provenance-identity=")
                || arg.starts_with("--provenance-issuer=") =>
            {
                None
            }
            "-g" => Some("--global".to_string()),
            _ => Some(s.clone()),
        })
        .collect::<Vec<_>>();
    let (cfg, rest) = super::config::parse_options(&options)?;
    exit.configure_output(&cfg);
    let json = exit.json;
    crate::base_cmd::warn_force(&cfg);
    let owner = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new("."));
    super::run_script::engines::check_developer(owner, &cfg)?;
    if rest == ["signatures"] {
        return signatures::audit(&cfg, &selection, args, json);
    }
    #[cfg(feature = "sigstore-tuf")]
    if selection.args.iter().any(|arg| {
        arg.starts_with("--provenance-identity=") || arg.starts_with("--provenance-issuer=")
    }) {
        return Err("EUSAGE: expected audit signatures with a provenance policy".into());
    }
    if rest == ["fix"]
        && let Some(root) = &selection.workspace_prefix
    {
        std::env::set_current_dir(root).map_err(|e| e.to_string())?;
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
    let arborist = if cfg.get("global") == Some("true") {
        Arborist::new_global(".", &[]).map_err(|e| e.to_string())?
    } else {
        Arborist::new(
            selection
                .workspace_prefix
                .as_deref()
                .unwrap_or_else(|| std::path::Path::new(".")),
        )
    };
    let level = threshold(cfg.get("audit-level").unwrap_or("info")).map_err(|e| e.to_string())?;
    let mut tree = arborist.load_audit_tree(fixing && !preview).map_err(|e| {
        if e.code == "ENOLOCK" {
            let color = cfg.color_for_tty(std::io::stderr().is_terminal());
            exit.listing = Some(("audit", color));
        }
        e.to_string()
    })?;
    let scope = selection.scope(args);
    let selected = scope.dependencies(&tree);
    let report = AuditReport::with_selection(
        Some(&tree),
        AuditOptions {
            omit: cfg.get_all("omit"),
            ..Default::default()
        },
        |location| selected.as_ref().is_none_or(|set| set.contains(location)),
    );
    let bulk = query(&cfg, &report)?;
    let (result, fail) = report.report(&bulk, level).map_err(|e| e.to_string())?;
    let (result, fail) = if fixing {
        let mode = if preview {
            fix::Mode::Preview
        } else {
            fix::Mode::Apply
        };
        let records = result["vulnerabilities"].as_object().unwrap();
        let scoped = scope.filtered() && !records.is_empty();
        let indirect = has_dependents(&tree, &result)
            && records.values().any(|entry| entry["isDirect"] == false);
        let rebuilt = if scoped || indirect {
            transitive::plan(&cfg, &arborist, &mut tree, &bulk, level, &scope)?
        } else {
            None
        };
        let (summary, fail) = match rebuilt {
            Some(plan) => plan,
            None if scoped => {
                return Err("EAUDIT: no compatible workspace repair".into());
            }
            None => fix::plan(&cfg, &mut tree, &bulk, &result, level, mode)?,
        };
        let additions = summary["add"].as_array().unwrap().len();
        let removals = summary["remove"].as_array().unwrap().len();
        let changes = summary["change"].as_array().unwrap().len();
        let total = additions + removals + changes;
        let mut added = 0;
        if !preview && total != 0 {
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
                let scope = Some(scope);
                super::ci::reify_selected(
                    &cfg,
                    Some(tree),
                    super::ci::RootScripts::Disabled,
                    true,
                    "audit",
                    scope,
                    None,
                )?;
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
            println!("Dry run, {total} proposed changes");
        } else {
            let counts = [
                ("added", additions + added),
                ("removed", removals),
                ("changed", changes - added),
            ];
            let parts = counts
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
    } else if has_dependents(&tree, &result) {
        let summary = report
            .calculate_with_policy(
                &bulk,
                level,
                |name| history(&cfg, name),
                |name| {
                    modpkg_pacote::registry::pick_options(&cfg, name)
                        .ok()?
                        .before
                },
            )
            .map_err(|e| e.to_string())?;
        (summary.json, summary.failed)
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
                    if let Some(dep) = via.as_str() {
                        println!("Depends on vulnerable versions of {}", dep.escape_default());
                        continue;
                    }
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

// Direct leaf repairs retain the release-window checks in fix::plan.
// For transitive advisories use the published parent constraints rather
// than treating the version recorded in an old lock as a requirement.
fn has_dependents(tree: &modpkg_arborist::Tree, result: &Value) -> bool {
    result["vulnerabilities"]
        .as_object()
        .into_iter()
        .flat_map(|entries| entries.values())
        .filter_map(|entry| entry["nodes"].as_array())
        .flatten()
        .filter_map(|location| tree.inventory.get(location.as_str()?))
        .any(|node| node.edges_in.iter().any(|(from, _)| !from.is_empty()))
}

fn history(
    cfg: &modpkg_config::Config,
    name: &str,
) -> Result<Option<Value>, modpkg_arborist::Error> {
    let invalid = || modpkg_arborist::Error::new("EAUDIT", "Invalid registry metadata");
    let spec = modpkg_npm_package_arg::resolve(Some(name), "*", std::path::Path::new("."))
        .map_err(|_| invalid())?;
    let escaped = spec.escaped_name.ok_or_else(invalid)?;
    let url = super::ping::endpoint(cfg.registry_for(name), &escaped).map_err(|_| invalid())?;
    match modpkg_pacote::registry::packument(url.as_str(), cfg) {
        Ok(pack) if pack["name"] == name && pack["versions"].is_object() => Ok(Some(pack)),
        Err(e) if e.contains("E404") || e.contains("HTTP 404") => Ok(None),
        Err(_) => Err(modpkg_arborist::Error::new(
            "EAUDIT",
            "Could not retrieve advisory version history",
        )),
        Ok(_) => Err(invalid()),
    }
}

pub(super) fn request_bulk(cfg: &modpkg_config::Config, body: &[u8]) -> Result<Value, String> {
    if cfg.offline() {
        return Err("ENOTCACHED: Cannot retrieve audit advisories in offline mode".into());
    }
    let registry = cfg
        .get("audit-registry")
        .or_else(|| cfg.get("registry"))
        .ok_or("Invalid registry")?;
    let endpoint = super::ping::endpoint(registry, "-/npm/v1/security/advisories/bulk")?;
    let bytes = modpkg_npm_registry_fetch::post_json(endpoint.as_str(), cfg, body)
        .map_err(|e| format!("audit endpoint returned an error: {e}"))?;
    serde_json::from_slice::<Value>(&bytes)
        .map_err(|_| "EAUDIT: Invalid registry advisory response".to_owned())
}

fn query(cfg: &modpkg_config::Config, report: &AuditReport<'_>) -> Result<Value, String> {
    report
        .request(|payload| {
            let body = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
            request_bulk(cfg, &body)
        })
        .map(|result| result.unwrap_or_else(|| json!({})))
}

// Advisory failures are nonfatal during reification. Report a count only
// after a registry response was successfully interpreted.
pub(super) fn installation(
    cfg: &modpkg_config::Config,
    arb: &Arborist,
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
    let report = AuditReport::for_install(arb, tree, options);
    let bulk = query(cfg, &report).ok()?;
    let (data, _) = report.report(&bulk, 0).ok()?;
    Some(data["metadata"].clone())
}
