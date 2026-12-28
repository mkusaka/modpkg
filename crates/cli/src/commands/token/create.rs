//! Create one token interactively. Only the newly issued token is displayed.
use modpkg_config::Source;
use serde_json::{Value, json};

const WARNING: &str = "Creating a token that can publish directly to the registry. Consider \
    --packages-and-scopes-permission=read-write-stage-only instead. See \
    https://gh.io/bypass-2fa-tokens-no-longer-publish.";

fn options(args: &[String]) -> Result<(Value, Vec<String>), String> {
    let mut body = json!({});
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let key = match flag {
            "--packages-all" | "--bypass-2fa" => {
                let enabled = inline.unwrap_or("true");
                if !matches!(enabled, "true" | "false") {
                    return Err("EUSAGE: invalid boolean option".into());
                }
                let field = flag[2..].replace('-', "_");
                if enabled == "true" {
                    body[field] = true.into();
                } else {
                    body.as_object_mut().unwrap().remove(&field);
                }
                continue;
            }
            "--name" => "name",
            "--token-description" => "description",
            "--expires" => "expires",
            "--packages" => "packages",
            "--scopes" => "scopes",
            "--orgs" => "orgs",
            "--orgs-permission" => "orgs_permission",
            "--packages-and-scopes-permission" => "packages_and_scopes_permission",
            "--cidr" => "cidr_whitelist",
            "--password" => return Err("EUSAGE: enter your password at the prompt".into()),
            _ => {
                rest.push(arg.clone());
                continue;
            }
        };
        let value = inline
            .or_else(|| it.next().map(String::as_str))
            .filter(|s| !s.is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control))
            .ok_or("EUSAGE: missing token option value")?;
        match key {
            "expires" => {
                let days = value
                    .parse::<u32>()
                    .ok()
                    .filter(|days| *days > 0)
                    .ok_or("EUSAGE: invalid expiration")?;
                body[key] = days.into();
            }
            "packages" | "scopes" | "orgs" | "cidr_whitelist" => {
                if body[key].is_null() {
                    body[key] = json!([]);
                }
                let values = body[key].as_array_mut().unwrap();
                for item in value.split(',').map(str::trim) {
                    if item.is_empty() {
                        return Err("EUSAGE: empty token option".into());
                    }
                    values.push(item.into());
                }
            }
            "orgs_permission" | "packages_and_scopes_permission"
                if !(matches!(value, "no-access" | "read-only" | "read-write")
                    || key == "packages_and_scopes_permission"
                        && value == "read-write-stage-only") =>
            {
                return Err("EUSAGE: invalid token permission".into());
            }
            _ => body[key] = value.into(),
        }
    }
    if !body["name"].is_string() {
        return Err("EUSAGE: mod token create --name <name> --registry <url>".into());
    }
    Ok((body, rest))
}

pub(super) fn execute(args: &[String], json: bool) -> Result<(), String> {
    let (body, rest) = options(args)?;
    let (cfg, fields) = super::super::config::parse_options(&rest)?;
    if !fields.is_empty() {
        return Err("EUSAGE: unexpected token create argument".into());
    }
    let registry = cfg.get("registry").ok_or("Invalid registry")?;
    let url = super::super::ping::endpoint(registry, "-/npm/v1/tokens")?;
    if url.scheme() != "https"
        || cfg.interpolated("registry")
        || cfg.get("dry-run").is_some_and(|v| v != "false")
        || cfg.get("cafile").is_some() && cfg.source("cafile") != Some(Source::User)
    {
        return Err("EREGISTRY: token creation requires a literal HTTPS registry".into());
    }
    super::super::stage::checked_write(&cfg, &url)?;
    let output = create(
        body,
        json,
        cfg.get("parseable") == Some("true"),
        || super::super::login::secret("Password: "),
        |text| {
            if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
                eprintln!("mod warn token {text}");
            }
        },
        |bytes| {
            let response = modpkg_npm_registry_fetch::post_json(url.as_str(), &cfg, bytes)
                .map_err(|_| "Token creation failed")?;
            serde_json::from_slice(&response).map_err(|_| "Invalid token response".into())
        },
    )?;
    println!("{output}");
    Ok(())
}

fn create(
    mut body: Value,
    json: bool,
    parseable: bool,
    password: impl FnOnce() -> Result<String, String>,
    warn: impl FnOnce(&str),
    post: impl FnOnce(&[u8]) -> Result<Value, String>,
) -> Result<String, String> {
    if body["packages_and_scopes_permission"] == "read-write" {
        warn(WARNING);
    }
    body["password"] = password()?.into();
    let result = post(body.to_string().as_bytes())?;
    let token = result["token"]
        .as_str()
        .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
        .ok_or("Invalid token response")?;
    let mut output = serde_json::Map::new();
    for (key, value) in result.as_object().unwrap() {
        if !matches!(
            key.as_str(),
            "id" | "token" | "name" | "access" | "created" | "expires" | "cidr_whitelist"
        ) {
            continue;
        }
        let safe = |s: &str| {
            !s.chars().any(char::is_control) && !s.contains(body["password"].as_str().unwrap())
        };
        if value.as_str().is_some_and(safe)
            || key == "cidr_whitelist"
                && value
                    .as_array()
                    .is_some_and(|a| a.iter().all(|v| v.as_str().is_some_and(safe)))
        {
            output.insert(key.clone(), value.clone());
        }
    }
    if !output.contains_key("token") {
        return Err("Invalid token response".into());
    }
    if json {
        return serde_json::to_string_pretty(&output).map_err(|_| "Invalid token response".into());
    }
    let text = |v: &Value| match v.as_array() {
        Some(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        None => v.as_str().unwrap_or_default().to_string(),
    };
    if parseable {
        return Ok(output
            .iter()
            .map(|(k, v)| format!("{k}\t{}", text(v)))
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let mut lines = vec![format!("Created token {token}")];
    if let Some(cidr) = output.get("cidr_whitelist").filter(|v| v[0].is_string()) {
        lines.push(format!("with IP whitelist: {}", text(cidr)));
    }
    if let Some(expires) = output.get("expires") {
        lines.push(format!("expires: {}", text(expires)));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests;
