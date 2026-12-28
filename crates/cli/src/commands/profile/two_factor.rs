//! Authenticated, interactive profile changes. Never include the registry body in errors.
use modpkg_config::{Config, Source};
use serde_json::{Value, json};
use std::io::{IsTerminal, stdout};
use url::Url;

pub(super) fn execute(
    cfg: &Config,
    url: &Url,
    mode: Option<&str>,
    pending: bool,
) -> Result<String, String> {
    if url.scheme() != "https"
        || cfg.get("cafile").is_some() && cfg.source("cafile") != Some(Source::User)
        || !stdout().is_terminal()
        || !std::io::stdin().is_terminal()
    {
        return Err("ENOTSUP: interactive two-factor changes require a terminal, trusted HTTPS registry and bearer login".into());
    }
    let auth = modpkg_npm_registry_fetch::get_auth(url.as_str(), cfg)
        .map_err(|_| "Invalid registry authorization")?
        .ok_or("ENEEDAUTH: profile login required")?;
    let upgraded;
    let cfg = if auth.as_bytes().starts_with(b"Basic ") && mode.is_some() {
        upgraded = migrate(cfg, url)?;
        &upgraded
    } else {
        cfg
    };
    update(
        mode,
        pending,
        super::super::login::secret,
        |body| {
            let bytes = modpkg_npm_registry_fetch::post_profile_with_otp_prompt(
                url.as_str(),
                cfg,
                body.to_string().as_bytes(),
                || {
                    super::super::login::secret(
                        "This operation requires a one-time password.\nEnter OTP:",
                    )
                    .map(Some)
                    .map_err(std::io::Error::other)
                },
            )
            .map_err(|_| "Unable to change two-factor authentication")?;
            let reply: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid profile")?;
            if !reply.is_object() || reply.get("error").is_some() {
                return Err("Invalid profile".into());
            }
            Ok(reply["tfa"].clone())
        },
        |uri, secret| {
            let code = render_qr(uri)?;
            println!("{}", instructions(&code, secret));
            Ok(())
        },
    )
}

// Migration is restricted to the exact user-level login. Ask for a fresh
// confirmation rather than copying the stored password into a JSON request.
fn migrate(cfg: &Config, profile: &Url) -> Result<Config, String> {
    use modpkg_config::{RegistryCredentials, nerf_dart};
    let (registry, _) = super::super::logout::registry(cfg)?;
    let raw = registry.as_str();
    let prefix = nerf_dart(raw).map_err(|_| "Invalid registry")?;
    let user = |name| {
        let key = format!("{prefix}:{name}");
        cfg.source(&key) == Some(Source::User) && !cfg.interpolated(&key)
    };
    if !(user("_auth") || user("username") && user("_password")) {
        return Err("ENEEDAUTH: expected a user login for this registry".into());
    }
    let target = super::super::ping::endpoint(raw, "-/npm/v1/tokens")?;
    super::super::stage::checked_write(cfg, &target)?;
    let auth = |url: &Url| {
        modpkg_npm_registry_fetch::get_auth(url.as_str(), cfg)
            .map_err(|_| "Invalid registry authorization")
    };
    if auth(&target)? != auth(profile)? || auth(&registry)? != auth(profile)? {
        return Err("ENEEDAUTH: conflicting registry credentials".into());
    }
    let password = super::super::login::secret("Confirm password to switch to bearer login: ")?;
    let payload = json!({"password":password, "readonly":false, "cidr_whitelist":[]});
    let response =
        modpkg_npm_registry_fetch::post_json(target.as_str(), cfg, payload.to_string().as_bytes())
            .map_err(|_| "Unable to upgrade the registry login")?;
    let result: Value =
        serde_json::from_slice(&response).map_err(|_| "Invalid registry response")?;
    let token = result["token"].as_str().filter(|s| !s.is_empty() && result.get("error").is_none())
        .ok_or_else(|| format!("Your registry {raw} does not seem to support bearer tokens. Bearer tokens are required for two-factor authentication."))?;
    let mut next = cfg.clone();
    next.set_user_credentials(
        raw,
        &RegistryCredentials {
            token: Some(token.into()),
            ..Default::default()
        },
    )
    .map_err(|_| "Invalid registry response")?;
    let actual = modpkg_npm_registry_fetch::get_auth(profile.as_str(), &next)
        .map_err(|_| "Invalid registry authorization")?;
    if !actual.is_some_and(|v| v.as_bytes() == format!("Bearer {token}").as_bytes()) {
        return Err("ENEEDAUTH: conflicting profile authorization".into());
    }
    super::super::login::save_login(cfg, &registry, None, token.into())?;
    Ok(next)
}

fn render_qr(uri: &str) -> Result<String, String> {
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::new(uri).map_err(|_| INVALID)?;
    Ok(code
        .render::<Dense1x2>()
        .dark_color(Dense1x2::Light)
        .light_color(Dense1x2::Dark)
        .build())
}

fn instructions(code: &str, key: &str) -> String {
    format!("Scan into your authenticator app:\n{code}\n Or enter code: {key}")
}

const INVALID: &str = "Unknown error enabling two-factor authentication. Expected otpauth URL";

fn update(
    mode: Option<&str>,
    pending: bool,
    mut read: impl FnMut(&str) -> Result<String, String>,
    mut post: impl FnMut(Value) -> Result<Value, String>,
    display: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<String, String> {
    let password = read("Password: ")?;
    if pending || mode.is_none() {
        let response = post(json!({"tfa":{"password":password,"mode":"disable"}}))?;
        if mode.is_none() {
            if !response.is_null() && response != false {
                return Err("Unable to confirm two-factor authentication was disabled".into());
            }
            return Ok("Two factor authentication disabled.".into());
        }
    }
    let mode = mode.ok_or("Missing mode")?;
    let challenge = post(json!({"tfa":{"password":password,"mode":mode}}))?;
    if challenge["mode"] == mode && challenge["pending"] != true {
        return Ok(format!("Two factor authentication mode changed to: {mode}"));
    }
    if challenge.is_null() {
        return Err(format!("{INVALID}, got: null"));
    }
    let raw = challenge
        .as_str()
        .filter(|s| s.starts_with("otpauth://"))
        .ok_or(INVALID)?;
    let uri = Url::parse(raw).map_err(|_| INVALID)?;
    let mut keys = uri.query_pairs().filter(|(name, _)| name == "secret");
    let (_, key) = keys.next().ok_or(INVALID)?;
    if keys.next().is_some() || !valid_code(&key) {
        return Err(INVALID.into());
    }
    display(raw, &key)?;
    let otp = read("And an OTP code from your authenticator: ")?;
    if !valid_code(&otp) {
        return Err("Invalid OTP".into());
    }
    let result = post(json!({"tfa":[otp]}))?;
    let codes = result
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("Missing recovery codes")?;
    let mut message = String::from(
        "2FA successfully enabled. Below are your recovery codes, please print these out.\nYou will need these to recover access to your account if you lose your authentication device.",
    );
    for value in codes {
        let code = value
            .as_str()
            .filter(|v| valid_code(v))
            .ok_or("Invalid recovery code")?;
        message.push_str("\n\t");
        message.push_str(code);
    }
    Ok(message)
}

fn valid_code(value: &str) -> bool {
    (1..=256).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'='))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(mode: &str, pending: bool, challenge: Value) -> String {
        let mut requests = Vec::new();
        let error = update(
            Some(mode),
            pending,
            |prompt| {
                assert_eq!(prompt, "Password: ");
                Ok("fixture".into())
            },
            |body| {
                requests.push(body);
                Ok(challenge.clone())
            },
            |_, _| panic!("invalid challenge displayed"),
        )
        .unwrap_err();
        if pending {
            assert_eq!(
                requests.remove(0),
                json!({"tfa":{"mode":"disable","password":"fixture"}})
            );
        }
        assert_eq!(
            requests,
            [json!({"tfa":{"mode":mode,"password":"fixture"}})]
        );
        error
    }

    #[test]
    fn invalid_url() {
        for url in [
            "http://foo?secret=1234",
            "otpauth://foo?secret=%1b",
            "otpauth://foo?secret=a&secret=b",
        ] {
            assert_eq!(invalid("auth-only", true, json!(url)), INVALID);
        }
    }

    #[test]
    fn null_challenge_auth_only() {
        assert_eq!(
            invalid("auth-only", false, Value::Null),
            format!("{INVALID}, got: null")
        );
    }

    #[test]
    fn null_challenge_default() {
        assert_eq!(
            invalid("auth-and-writes", false, Value::Null),
            format!("{INVALID}, got: null")
        );
    }

    #[test]
    fn pending_enrollment() {
        let mut answers = ["fixture", "123456"].into_iter();
        let mut requests = Vec::new();
        let mut output = String::new();
        let message = update(
            Some("auth-only"),
            true,
            |_| Ok(answers.next().unwrap().into()),
            |body| {
                requests.push(body);
                Ok(match requests.len() {
                    1 => Value::Null,
                    2 => json!("otpauth://foo?secret=1234"),
                    3 => json!(["123456", "789101"]),
                    _ => unreachable!(),
                })
            },
            |uri, key| {
                assert_eq!(uri, "otpauth://foo?secret=1234");
                let qr = render_qr(uri)?;
                assert!(qr.lines().count() > 10);
                assert!(!qr.contains("1234"));
                output = instructions("qrcode", key);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            requests,
            [
                json!({"tfa":{"password":"fixture","mode":"disable"}}),
                json!({"tfa":{"password":"fixture","mode":"auth-only"}}),
                json!({"tfa":["123456"]}),
            ]
        );
        assert_eq!(
            format!("{output}\n{message}"),
            "Scan into your authenticator app:\nqrcode\n Or enter code: 1234\n2FA successfully enabled. Below are your recovery codes, please print these out.\nYou will need these to recover access to your account if you lose your authentication device.\n\t123456\n\t789101"
        );
    }
}
