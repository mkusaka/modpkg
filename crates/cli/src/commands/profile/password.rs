//! Interactive npm profile password changes. Never render the registry reply.
use modpkg_config::{Config, Source};
use serde_json::{Value, json};

pub(super) fn execute(cfg: &Config, json: bool, parseable: bool) -> Result<(), String> {
    let registry = cfg.get("registry").ok_or("invalid registry")?;
    let url = super::super::ping::endpoint(registry, "-/npm/v1/user")?;
    if url.scheme() != "https"
        || cfg.interpolated("registry")
        || cfg.get("dry-run").is_some_and(|v| v != "false")
        || cfg.get("cafile").is_some() && cfg.source("cafile") != Some(Source::User)
    {
        return Err("EREGISTRY: password changes require a literal HTTPS registry and trusted TLS configuration".into());
    }
    super::super::stage::checked_write(cfg, &url)?;
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg)
        .map_err(|_| "Unable to read profile")?;
    let current: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid registry profile")?;
    let message = update(
        &current,
        super::super::login::secret,
        |warning| eprintln!("mod warn {warning}"),
        |body| {
            let reply = modpkg_npm_registry_fetch::post_json(url.as_str(), cfg, body)
                .map_err(|_| "Unable to update password")?;
            serde_json::from_slice(&reply).map_err(|_| "Invalid registry profile".into())
        },
    )?;
    if json {
        println!("{{}}");
    } else if parseable {
        println!("password\tundefined");
    } else {
        println!("{message}");
    }
    Ok(())
}

fn update(
    current: &Value,
    mut read: impl FnMut(&str) -> Result<String, String>,
    mut warn: impl FnMut(&str),
    post: impl FnOnce(&[u8]) -> Result<Value, String>,
) -> Result<&'static str, String> {
    let mut body = super::writable_fields(current.as_object().ok_or("Invalid profile")?)?;
    let old = read("Current password: ")?;
    let new = loop {
        let value = read("New password: ")?;
        if value == read("       Again:     ")? {
            break value;
        }
        warn("profile Passwords do not match, please try again.");
    };
    body["password"] = json!({"old": old, "new": new});
    let reply = post(body.to_string().as_bytes())?;
    if !reply.is_object() || reply.get("error").is_some() {
        return Err("Unable to update password".into());
    }
    Ok("Set password")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_password() {
        let mut prompts = Vec::new();
        let result = update(
            &json!({"email":"user@example.test","token":"ignored"}),
            |label| {
                prompts.push(label.to_string());
                Ok(if prompts.len() == 1 { "old" } else { "new" }.into())
            },
            |_| panic!("unexpected warning"),
            |bytes| {
                let sent: Value = serde_json::from_slice(bytes).unwrap();
                assert_eq!(
                    sent,
                    json!({"email":"user@example.test","password":{"old":"old","new":"new"}})
                );
                Ok(json!({"password":"must never appear in output"}))
            },
        );
        assert_eq!(
            prompts,
            ["Current password: ", "New password: ", "       Again:     "]
        );
        assert_eq!(result.unwrap(), "Set password");
    }

    #[test]
    fn password_confirmation_mismatch() {
        let mut answers = ["old", "different", "new", "new", "new"].into_iter();
        let mut warnings = Vec::new();
        let result = update(
            &json!({}),
            |_| Ok(answers.next().unwrap().into()),
            |warning| warnings.push(warning.to_string()),
            |bytes| {
                let sent: Value = serde_json::from_slice(bytes).unwrap();
                assert_eq!(sent, json!({"password":{"old":"old","new":"new"}}));
                Ok(json!({}))
            },
        );
        assert_eq!(answers.next(), None);
        assert_eq!(
            warnings,
            ["profile Passwords do not match, please try again."]
        );
        assert_eq!(result.unwrap(), "Set password");
    }

    #[test]
    fn aborted_confirmation_never_posts() {
        let result = update(
            &json!({}),
            |_| Err("cancelled".into()),
            |_| panic!(),
            |_| panic!(),
        );
        assert_eq!(result.unwrap_err(), "cancelled");
    }
}
