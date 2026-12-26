//! npm/cli lib/commands/org.js and libnpmorg.ls.
use super::access::{endpoint, entity, read};
use std::collections::BTreeMap;
pub fn org(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, fields) = super::config::parse_options(args)?;
    let usage = "EUSAGE: mod org ls <organization> [user]";
    let [command, scope, rest @ ..] = fields.as_slice() else {
        return Err(usage.into());
    };
    let (org, team) = entity(scope)?;
    if !matches!(command.as_str(), "ls" | "list") || team.is_some() || rest.len() > 1 {
        return Err(usage.into());
    }
    let data = read(&cfg, &endpoint(&cfg, &format!("-/org/{org}/user"))?)?;
    let mut roster = BTreeMap::new();
    for (name, value) in data.as_object().ok_or("invalid registry roster")? {
        if rest.first().is_none_or(|user| name == user) {
            roster.insert(name, value.as_str().ok_or("invalid registry role")?);
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&roster).unwrap());
    } else {
        let separator = if cfg.get("parseable") == Some("true") {
            println!("user\trole");
            "\t"
        } else {
            " - "
        };
        for (name, role) in roster {
            println!(
                "{}{separator}{}",
                name.escape_default(),
                role.escape_default()
            );
        }
    }
    Ok(())
}
