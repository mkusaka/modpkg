//! npm/cli lib/commands/team.js and libnpmteam.lsTeams/lsUsers.
use super::access::{endpoint, entity, read};
pub fn team(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    let usage = "EUSAGE: mod team ls <organization>[:team]";
    let [command, raw] = fields.as_slice() else {
        return Err(usage.into());
    };
    if !matches!(command.as_str(), "ls" | "list") {
        return Err(usage.into());
    }
    let (org, team) = entity(raw)?;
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
