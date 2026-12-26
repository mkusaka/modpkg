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
