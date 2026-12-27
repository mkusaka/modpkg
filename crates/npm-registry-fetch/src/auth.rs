//! Longest registry key first, as in npm-registry-fetch/lib/auth.js.
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_config::Config;
use std::io::{self, Error, ErrorKind};
use ureq::http::HeaderValue;
use url::{Position, Url};

pub fn authorization(url: &Url, config: &Config) -> io::Result<Option<HeaderValue>> {
    let invalid = || {
        Error::new(
            ErrorKind::InvalidInput,
            "invalid scoped registry credentials",
        )
    };
    let mut key = format!("//{}", &url[Position::BeforeHost..Position::AfterPath]);
    while key.len() > 2 {
        let read = |field: &str| {
            config
                .get(&format!("{key}:{field}"))
                .filter(|v| !v.is_empty())
        };
        let auth = if let Some(t) = read("_authToken") {
            Some(format!("Bearer {t}"))
        } else if let Some(a) = read("_auth") {
            Some(format!("Basic {a}"))
        } else if let (Some(user), Some(password)) = (read("username"), read("_password")) {
            let decoded = STANDARD.decode(password).map_err(|_| invalid())?;
            let mut both = format!("{user}:").into_bytes();
            both.extend(decoded);
            Some(format!("Basic {}", STANDARD.encode(both)))
        } else {
            None
        };
        if let Some(value) = auth {
            if url.scheme() != "https" {
                return Err(Error::new(
                    ErrorKind::PermissionDenied,
                    "registry authentication requires HTTPS",
                ));
            }
            if value.contains("${") {
                return Err(invalid());
            }
            let mut header = HeaderValue::from_str(&value).map_err(|_| invalid())?;
            header.set_sensitive(true);
            return Ok(Some(header));
        }
        if key.ends_with('/') {
            key.pop();
        } else {
            key.truncate(key.rfind('/').unwrap_or(0) + 1);
        }
    }
    Ok(None)
}

/// Resolve a local Basic user without ever returning the password or token.
pub(super) fn username(url: &Url, c: &Config) -> io::Result<Option<String>> {
    let Some(header) = authorization(url, c)? else {
        return Ok(None);
    };
    let Some(encoded) = header.to_str().ok().and_then(|s| s.strip_prefix("Basic ")) else {
        return Ok(None);
    };
    let invalid = || Error::new(ErrorKind::InvalidInput, "invalid registry credentials");
    let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
    let plain = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    plain
        .split_once(':')
        .map(|(user, _)| user.to_string())
        .filter(|user| !user.is_empty())
        .map(Some)
        .ok_or_else(invalid)
}

/// Explicit OTPs are scoped to one selected HTTPS registry and its path prefix.
/// Never use a project-provided passcode or forward one to a different registry.
pub(super) fn otp(url: &Url, config: &Config) -> io::Result<Option<HeaderValue>> {
    use modpkg_config::Source;
    let Some(code) = config.get("otp").filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if !matches!(
        config.source("otp"),
        Some(Source::Environment | Source::Cli)
    ) {
        return Ok(None);
    }
    check_otp_scope(url, config)?;
    otp_value(code).map(Some)
}

pub(super) fn check_otp_scope(url: &Url, config: &Config) -> io::Result<()> {
    use modpkg_config::Source;
    let denied = || {
        Error::new(
            ErrorKind::PermissionDenied,
            "OTP requires an explicit matching HTTPS registry",
        )
    };
    let base = config
        .get("registry")
        .filter(|_| config.source("registry") == Some(Source::Cli))
        .ok_or_else(denied)?;
    let registry = super::endpoint(base, "").map_err(|_| denied())?;
    if config.interpolated("registry")
        || registry.scheme() != "https"
        || url.origin() != registry.origin()
        || !url.path().starts_with(registry.path())
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(denied());
    }
    Ok(())
}

pub(super) fn otp_value(code: &str) -> io::Result<HeaderValue> {
    let invalid = || Error::new(ErrorKind::InvalidInput, "invalid one-time password");
    if code.is_empty() || code.contains("${") || !code.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid());
    }
    let mut header = HeaderValue::from_str(code).map_err(|_| invalid())?;
    header.set_sensitive(true);
    Ok(header)
}
