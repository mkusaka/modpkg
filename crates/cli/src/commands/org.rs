//! npm/cli lib/commands/org.js and libnpmorg.
use super::access::{endpoint, entity, read};

pub fn org(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, fields, silent) = super::access::membership_options(args)?;
    let usage = concat!(
        "EUSAGE: Usage: mod org ls <organization> [user] | ",
        "set <org> <user> [role] | rm <org> <user>"
    );
    if fields
        .first()
        .is_some_and(|v| matches!(v.as_str(), "ls" | "list" | "add" | "set" | "rm"))
        && fields.get(1).is_none_or(String::is_empty)
    {
        return Err("EUSAGE: First argument `orgname` is required.".into());
    }
    let [command, scope, rest @ ..] = fields.as_slice() else {
        return Err(usage.into());
    };
    let (org, team) = entity(scope.strip_prefix('~').unwrap_or(scope))?;
    if team.is_some() {
        return Err(usage.into());
    }
    if matches!(command.as_str(), "add" | "set" | "rm") {
        if rest.first().is_none_or(String::is_empty) {
            return Err("EUSAGE: Second argument `username` is required.".into());
        }
        let (user, role) = match rest {
            [user] => (user, "developer"),
            [user, role] if command != "rm" => (user, role.as_str()),
            _ => return Err(usage.into()),
        };
        let (user, t) = entity(user.strip_prefix('~').unwrap_or(user))?;
        let role = if role.is_empty() { "developer" } else { role };
        if !matches!(role, "owner" | "admin" | "developer") {
            return Err("EUSAGE: Third argument `role` must be one of `owner`, `admin`, or `developer`, with `developer` being the default value if omitted.".into());
        }
        if t.is_some() {
            return Err(usage.into());
        }
        return change(
            &cfg,
            org,
            user,
            (command != "rm").then_some(role),
            json,
            silent,
        );
    }
    if !matches!(command.as_str(), "ls" | "list") || rest.len() > 1 {
        return Err(usage.into());
    }
    let data = read(&cfg, &endpoint(&cfg, &format!("-/org/{org}/user"))?)?;
    let mut roster = serde_json::Map::new();
    for (name, value) in data.as_object().ok_or("invalid registry roster")? {
        if rest.first().is_none_or(|user| name == user) {
            let role = value.as_str().ok_or("invalid registry role")?;
            roster.insert(name.clone(), role.into());
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&roster).unwrap());
    } else {
        let parseable = cfg.get("parseable") == Some("true");
        if silent && !parseable {
            return Ok(());
        }
        let separator = if parseable {
            println!("user\trole");
            "\t"
        } else {
            roster.sort_keys();
            " - "
        };
        for (name, role) in roster {
            println!(
                "{}{separator}{}",
                name.escape_default(),
                role.as_str().unwrap().escape_default()
            );
        }
    }
    Ok(())
}

fn change(
    cfg: &modpkg_config::Config,
    org: &str,
    user: &str,
    role: Option<&str>,
    json: bool,
    silent: bool,
) -> Result<(), String> {
    use modpkg_npm_registry_fetch::{delete_json, put_json};
    use serde_json::{Value, json};
    let url = endpoint(cfg, &format!("-/org/{org}/user"))?;
    if cfg.get("dry-run") == Some("true") {
        if json {
            println!(
                "{}",
                json!({"dryRun":true,"org":org,"user":user,"role":role,"action":if role.is_some(){"set"}else{"rm"}})
            );
        } else if silent {
            return Ok(());
        } else if let Some(role) = role {
            println!("Would set {user} as {role} in {org}.");
        } else {
            println!("Would remove {user} from {org}.");
        }
        return Ok(());
    }
    super::deprecate::check_registry(cfg, &url)?;
    let parseable = cfg.get("parseable") == Some("true");
    let plural = |n| if n == 1 { "" } else { "s" };
    if let Some(role) = role {
        let body = json!({"user":user,"role":role});
        let bytes =
            put_json(url.as_str(), cfg, body.to_string().as_bytes()).map_err(|e| e.to_string())?;
        let data: Value =
            serde_json::from_slice(&bytes).map_err(|_| "invalid membership response")?;
        if data["org"]["name"] != org || data["user"] != user || data["role"] != role {
            return Err("unexpected registry membership response".into());
        }
        let size = data["org"]["size"]
            .as_u64()
            .ok_or("invalid membership count")?;
        if json {
            let result = json!({"org":{"name":org,"size":size},"user":user,"role":role});
            println!("{}", serde_json::to_string_pretty(&result).unwrap());
        } else if parseable {
            println!("org\torgsize\tuser\trole\n{org}\t{size}\t{user}\t{role}");
        } else if !silent {
            println!(
                "Added {user} as {role} to {org}. You now have {size} member{} in this org.",
                plural(size)
            );
        }
    } else {
        let body = json!({"user":user});
        delete_json(url.as_str(), cfg, body.to_string().as_bytes()).map_err(|e| e.to_string())?;
        let roster = read(cfg, &url)
            .map_err(|e| format!("Member removed. Could not refresh roster: {e}"))?;
        let count = roster
            .as_object()
            .ok_or("Member removed. Invalid roster response.")?
            .len() as u64;
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"user":user,"org":org,"userCount":count,"deleted":true})
                )
                .unwrap()
            );
        } else if parseable {
            println!("user\torg\tuserCount\tdeleted\n{user}\t{org}\t{count}\ttrue");
        } else if !silent {
            println!(
                "Successfully removed {user} from {org}. You now have {count} member{} in this org.",
                plural(count)
            );
        }
    }
    Ok(())
}
