//! Per-request npm-registry-fetch forceAuth. No npmrc option constructs it.
use super::{
    Config, ExtraHeaders, GetOptions, buffered, client_identity, endpoint, request_with_headers,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{self, Error, ErrorKind},
    path::Path,
};
use ureq::{http::HeaderValue, tls::ClientCert};

/// The password field is base64-encoded, as in npm's forceAuth object.
#[derive(Default)]
pub struct ForceAuth<'a> {
    pub token: Option<&'a str>,
    pub auth: Option<&'a str>,
    pub username: Option<&'a str>,
    pub password: Option<&'a str>,
    pub certificate: Option<(&'a Path, &'a Path)>,
}

impl ForceAuth<'_> {
    pub(super) fn header(&self) -> io::Result<HeaderValue> {
        let invalid = || Error::new(ErrorKind::InvalidInput, "invalid explicit credentials");
        let value = if let Some(token) = self.token.filter(|s| !s.is_empty()) {
            format!("Bearer {token}")
        } else if let Some(encoded) = self.auth.filter(|s| !s.is_empty()) {
            format!("Basic {encoded}")
        } else {
            let user = self
                .username
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            let password = self.password.ok_or_else(invalid)?;
            let mut bytes = format!("{user}:").into_bytes();
            bytes.extend(STANDARD.decode(password).map_err(|_| invalid())?);
            format!("Basic {}", STANDARD.encode(bytes))
        };
        if value.contains("${") {
            return Err(invalid());
        }
        let mut header = HeaderValue::from_str(&value).map_err(|_| invalid())?;
        header.set_sensitive(true);
        Ok(header)
    }

    pub(super) fn client(&self) -> io::Result<Option<ClientCert>> {
        let Some((cert, key)) = self.certificate else {
            return Ok(None);
        };
        client_identity::Pair { cert, key }
            .client()?
            .map(Some)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, "missing explicit TLS identity"))
    }
}

/// Use a caller-selected registry and relative path. Never forward credentials
/// on a redirect or reuse the registry's configured authorization or TLS pair.
pub fn get_with_force_auth(
    registry: &str,
    path: &str,
    config: &Config,
    credentials: ForceAuth<'_>,
) -> io::Result<Vec<u8>> {
    let url = endpoint(registry, path).map_err(Error::other)?;
    if url.scheme() != "https" {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "explicit authentication requires HTTPS",
        ));
    }
    request_with_headers(
        url.as_str(),
        config,
        false,
        None,
        &GetOptions::default(),
        ExtraHeaders::Forced(credentials),
        buffered,
    )
    .map(|(body, _)| body)
}
