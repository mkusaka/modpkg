//! npm/cli lib/commands/team.js and libnpmteam.
use super::access::{endpoint, entity, read};
pub fn team(args: &[String], json: bool) -> Result<(), String> {
    let args = super::workspaces::unscoped_args(args)?;
    let (cfg, fields, silent) = super::access::membership_options(&args)?;
    let usage = "EUSAGE: mod team ls <org>[:team] | create|destroy <org>:<team> | add|rm <org>:<team> <user>";
    let [command, raw, rest @ ..] = fields.as_slice() else {
        return Err(usage.into());
    };
    let (org, team) = entity(raw)?;
    if !matches!(command.as_str(), "ls" | "list") {
        let team = team.ok_or(usage)?;
        let user = match (command.as_str(), rest) {
            ("create" | "destroy", []) => None,
            ("add" | "rm", [user]) => {
                let (user, t) = entity(user)?;
                if t.is_some() {
                    return Err(usage.into());
                }
                Some(user)
            }
            _ => return Err(usage.into()),
        };
        return change(&cfg, org, team, command, user, json, silent);
    }
    if !rest.is_empty() {
        return Err(usage.into());
    }
    let path = match team {
        Some(name) => format!("-/team/{org}/{name}/user"),
        None => format!("-/org/{org}/team"),
    };
    let mut url = endpoint(&cfg, &path)?;
    url.set_query(Some("format=cli"));
    let data = read(&cfg, &url)?;
    let mut rows = data
        .as_array()
        .ok_or("invalid team response")?
        .iter()
        .map(|v| v.as_str().ok_or("invalid team member"))
        .collect::<Result<Vec<_>, _>>()?;
    rows.sort_unstable();
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).unwrap());
    } else {
        let parseable = cfg.get("parseable") == Some("true");
        if silent && !parseable {
            return Ok(());
        }
        if !parseable {
            let noun = if team.is_some() { "user" } else { "team" };
            let plural = if rows.len() == 1 { "" } else { "s" };
            let more = if rows.is_empty() { "" } else { ":" };
            println!(
                "@{} has {} {noun}{plural}{more}",
                raw.trim_start_matches('@'),
                rows.len()
            );
        }
        let prefix = if parseable || team.is_some() { "" } else { "@" };
        for row in rows {
            println!("{prefix}{}", row.escape_default());
        }
    }
    Ok(())
}

fn change(
    cfg: &modpkg_config::Config,
    org: &str,
    team: &str,
    command: &str,
    user: Option<&str>,
    json: bool,
    silent: bool,
) -> Result<(), String> {
    use modpkg_npm_registry_fetch::{delete, delete_json, put_json};
    use serde_json::json;
    let entity = format!("{org}:{team}");
    let (path, action, description) = match (command, user) {
        ("create", None) => (
            format!("-/org/{org}/team"),
            "created",
            format!("+@{entity}"),
        ),
        ("destroy", None) => (
            format!("-/team/{org}/{team}"),
            "deleted",
            format!("-@{entity}"),
        ),
        ("add", Some(user)) => (
            format!("-/team/{org}/{team}/user"),
            "added",
            format!("{user} added to @{entity}"),
        ),
        ("rm", Some(user)) => (
            format!("-/team/{org}/{team}/user"),
            "removed",
            format!("{user} removed from @{entity}"),
        ),
        _ => return Err("EUSAGE: invalid team arguments".into()),
    };
    let url = endpoint(cfg, &path)?;
    if cfg.get("dry-run") == Some("true") {
        if json {
            println!(
                "{}",
                json!({"team":entity,"user":user,"action":command,"dryRun":true})
            );
        } else if !silent {
            println!("Dry run: {description}");
        }
        return Ok(());
    }
    super::deprecate::check_registry(cfg, &url)?;
    let body = match user {
        Some(user) => json!({"user":user}),
        None => json!({"name":team}),
    }
    .to_string();
    match command {
        "destroy" => delete(url.as_str(), cfg),
        "rm" => delete_json(url.as_str(), cfg, body.as_bytes()),
        _ => put_json(url.as_str(), cfg, body.as_bytes()),
    }
    .map_err(|e| e.to_string())?;
    if json {
        let mut response = json!({(action):true,"team":entity});
        if let Some(user) = user {
            response["user"] = user.into();
        }
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    } else if cfg.get("parseable") == Some("true") {
        let user = user.map(|u| format!("{u}\t")).unwrap_or_default();
        println!("{user}{entity}\t{action}");
    } else if !silent {
        println!("{description}");
    }
    Ok(())
}
