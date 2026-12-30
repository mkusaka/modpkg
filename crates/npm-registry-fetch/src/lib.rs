//! Registry transport with scoped credentials and idempotent retries.
mod auth;
mod client_identity;
mod deflate;
mod force_auth;
pub use force_auth::{ForceAuth, get_with_force_auth};
pub mod oidc;
mod options;
mod otp;
pub use options::{GetOptions, RegistryAccount, get_with_options, registry_account};
pub use otp::{get_with_otp_prompt, post_profile_with_otp_prompt};
pub mod errors;
pub mod json_stream;
mod request;
pub use request::{get_verified, pick_registry, request_url, request_url_with_query_string};
pub mod metadata;
mod pool;
#[cfg(test)]
mod upstream;
use pool::agent_for;
pub mod web_login;
use modpkg_config::Config;
use std::{
    io::{self, Error, ErrorKind},
    time::Duration,
};
use url::Url;
fn checked_url(raw: &str) -> io::Result<Url> {
    if raw.contains('\\') || raw.chars().any(char::is_control) {
        return Err(Error::new(ErrorKind::InvalidInput, "invalid registry URL"));
    }
    let url =
        Url::parse(raw).map_err(|_| Error::new(ErrorKind::InvalidInput, "invalid registry URL"))?;
    checked_http_url(url)
}

fn checked_http_url(url: Url) -> io::Result<Url> {
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "unsupported registry URL",
        ));
    }
    Ok(url)
}
/// Append registry paths without losing the configured path prefix or
/// interpreting an escaped scoped package name as a directory.
pub fn endpoint(registry: &str, path: &str) -> Result<Url, String> {
    let invalid = "Invalid registry URL";
    let mut url = checked_url(registry).map_err(|_| invalid)?;
    if url.query().is_some()
        || url.fragment().is_some()
        || registry.contains('\\')
        || registry.chars().any(char::is_control)
        || path.contains(['?', '#', '\\'])
        || path.chars().any(char::is_control)
        || path.starts_with('/')
        || path.split('/').any(|part| {
            matches!(
                part.to_ascii_lowercase().replace("%2e", ".").as_str(),
                "." | ".."
            )
        })
    {
        return Err(invalid.into());
    }
    let base = format!("{}/", url.path().trim_end_matches('/'));
    url.set_path(&format!("{base}{path}"));
    if !url.path().starts_with(&base) {
        return Err(invalid.into());
    }
    Ok(url)
}
/// Test a full tarball URL against the configured origin and directory.
pub fn in_registry(registry: &str, raw: &str) -> bool {
    let Ok(base) = endpoint(registry, "") else {
        return false;
    };
    let Ok(candidate) = checked_url(raw) else {
        return false;
    };
    candidate.query().is_none()
        && candidate.fragment().is_none()
        && !raw.contains('\\')
        && !raw.chars().any(char::is_control)
        && candidate.origin() == base.origin()
        && candidate.path().starts_with(base.path())
}
/// Resolve a sensitive HTTPS authorization header for this exact URL.
pub fn get_auth(raw: &str, c: &Config) -> io::Result<Option<ureq::http::HeaderValue>> {
    auth::authorization(&checked_url(raw)?, c)
}
pub fn basic_username(raw: &str, c: &Config) -> io::Result<Option<String>> {
    auth::username(&checked_url(raw)?, c)
}

pub fn public_metadata(raw: &str, c: &Config) -> io::Result<bool> {
    let url = checked_url(raw)?;
    Ok(auth::authorization(&url, c)?.is_none()
        && client_identity::scoped(&url, c).is_none()
        && url.query().is_none()
        && url.fragment().is_none())
}
pub fn get(raw: &str) -> io::Result<Vec<u8>> {
    get_with_config(raw, &Config::default())
}
fn setting(c: &Config, key: &str, default: u64) -> io::Result<u64> {
    c.get(key).map_or(Ok(default), |s| {
        if let Ok(n) = s.parse::<u64>() {
            return Ok(n);
        }
        // npm accepts numeric notation before passing retry counts and
        // timeouts to fetch. Require an integer in range at this boundary.
        modpkg_config::typed_field::number(s)
            .and_then(|n| n.as_f64())
            .filter(|n| n.fract() == 0.0 && (0.0..u64::MAX as f64).contains(n))
            .map(|n| n as u64)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, format!("invalid {key}")))
    })
}
fn load_roots(path: &str) -> io::Result<ureq::tls::RootCerts> {
    use ureq::tls::{PemItem, RootCerts, parse_pem};
    let bytes = std::fs::read(path)?;
    let mut certs = Vec::new();
    for item in parse_pem(&bytes) {
        if let PemItem::Certificate(cert) =
            item.map_err(|_| Error::new(ErrorKind::InvalidData, "Invalid CA bundle"))?
        {
            certs.push(cert)
        }
    }
    if certs.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "No certificates in CA bundle",
        ));
    }
    Ok(RootCerts::new_with_certs(&certs))
}

fn new_agent(url: &Url, c: &Config) -> io::Result<ureq::Agent> {
    let timeout = setting(c, "fetch-timeout", 300_000)?;
    let idle = match c.get("maxsockets") {
        Some(raw) => modpkg_config::typed_field::max_sockets(raw)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "invalid maxsockets"))?
            .min(128),
        None => 15,
    };
    let mut cfg = ureq::Agent::config_builder()
        .max_idle_connections(idle)
        .max_idle_connections_per_host(idle)
        .timeout_global((timeout != 0).then(|| Duration::from_millis(timeout)))
        .http_status_as_error(false)
        .max_redirects(0);
    if matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        cfg = cfg.proxy(None);
    } else if let Some(proxy) = c
        .get("https-proxy")
        .filter(|_| url.scheme() == "https")
        .or_else(|| c.get("proxy"))
    {
        let bypass = c.get("noproxy").is_some_and(|list| {
            list.split(',').map(str::trim).any(|p| {
                let host = url.host_str().unwrap_or_default();
                let name = p.trim_start_matches('.');
                p == "*"
                    || (!name.is_empty() && (host == name || host.ends_with(&format!(".{name}"))))
            })
        });
        cfg = cfg.proxy(if bypass || proxy == "false" {
            None
        } else {
            Some(
                ureq::Proxy::new(proxy)
                    .map_err(|_| Error::new(ErrorKind::InvalidInput, "Invalid proxy"))?,
            )
        });
    }
    if url.scheme() == "https"
        && let Some(path) = c.get("cafile")
    {
        use ureq::tls::TlsConfig;
        let tls = TlsConfig::builder().root_certs(load_roots(path)?).build();
        cfg = cfg.tls_config(tls);
    }
    let agent: ureq::Agent = cfg.build().into();
    Ok(agent)
}
/// Submit only a caller-prepared JSON payload. Do not replay it on redirects.
pub fn post_json(raw: &str, c: &Config, body: &[u8]) -> io::Result<Vec<u8>> {
    submit(raw, c, Submission::Post(body, "application/json"))
}
pub fn post_bytes(raw: &str, c: &Config, body: &[u8]) -> io::Result<Vec<u8>> {
    submit(raw, c, Submission::Post(body, "application/octet-stream"))
}
pub fn put_json(raw: &str, c: &Config, body: &[u8]) -> io::Result<Vec<u8>> {
    submit(raw, c, Submission::Put(body))
}
pub fn delete(raw: &str, c: &Config) -> io::Result<Vec<u8>> {
    submit(raw, c, Submission::Delete)
}
pub fn delete_json(raw: &str, c: &Config, body: &[u8]) -> io::Result<Vec<u8>> {
    submit(raw, c, Submission::DeleteJson(body))
}
/// Stream a single, non-replayable request. Compression is applied as the
/// transport pulls data from the reader, without buffering the entire input.
pub fn post_stream(
    raw: &str,
    c: &Config,
    mut input: impl io::Read,
    gzip: bool,
) -> io::Result<Vec<u8>> {
    submit(
        raw,
        c,
        Submission::Stream(&mut input, "application/octet-stream", gzip),
    )
}

pub fn post_gzip_json(raw: &str, c: &Config, mut body: &[u8]) -> io::Result<Vec<u8>> {
    submit(
        raw,
        c,
        Submission::Stream(&mut body, "application/json", true),
    )
}
enum Submission<'a> {
    Stream(&'a mut dyn io::Read, &'static str, bool),
    DeleteJson(&'a [u8]),
    Post(&'a [u8], &'static str),
    Put(&'a [u8]),
    Delete,
}
fn submit(raw: &str, c: &Config, method: Submission<'_>) -> io::Result<Vec<u8>> {
    submit_with_identity(raw, c, method, None)
}

fn identity_agent(c: &Config, pair: &client_identity::Pair<'_>) -> io::Result<ureq::Agent> {
    isolated_agent(c, pair.client()?)
}

fn isolated_agent(c: &Config, client: Option<ureq::tls::ClientCert>) -> io::Result<ureq::Agent> {
    // Never share a client certificate with other requests, redirects, or a
    // proxy. Only an explicit user CA may override the trust roots.
    use ureq::tls::TlsConfig;
    let timeout = setting(c, "fetch-timeout", 300_000)?;
    let mut tls = TlsConfig::builder().client_cert(client);
    if c.source("cafile") == Some(modpkg_config::Source::User)
        && let Some(path) = c.get("cafile")
        && std::path::Path::new(path).is_absolute()
    {
        tls = tls.root_certs(load_roots(path)?);
    }
    Ok(ureq::Agent::config_builder()
        .timeout_global((timeout != 0).then(|| Duration::from_millis(timeout)))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .tls_config(tls.build())
        .build()
        .into())
}

/// Check only for an identity scoped to an explicit publish destination.
pub fn publication_identity(url: &Url, c: &Config, stage: bool) -> io::Result<bool> {
    match client_identity::publication(url, c, stage) {
        Some(pair) => Ok(pair.client()?.is_some()),
        None => Ok(false),
    }
}

pub fn publication_versions(url: &Url, c: &Config) -> io::Result<Vec<u8>> {
    let Some(pair) = client_identity::publication(url, c, false) else {
        return get_with_config(url.as_str(), c);
    };
    request_with_headers(
        url.as_str(),
        c,
        false,
        None,
        &GetOptions::default(),
        ExtraHeaders::Identity(pair),
        buffered,
    )
    .map(|p| p.0)
}

pub fn publish_json(url: &Url, c: &Config, body: &[u8], stage: bool) -> io::Result<Vec<u8>> {
    let method = if stage {
        Submission::Post(body, "application/json")
    } else {
        Submission::Put(body)
    };
    let identity = client_identity::publication(url, c, stage);
    submit_with_identity(url.as_str(), c, method, identity)
}

fn submit_with_identity(
    raw: &str,
    c: &Config,
    method: Submission<'_>,
    identity: Option<client_identity::Pair<'_>>,
) -> io::Result<Vec<u8>> {
    submit_body(raw, c, method, identity)?
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| Error::other("failed to read registry response"))
}
fn submit_body(
    raw: &str,
    c: &Config,
    method: Submission<'_>,
    identity: Option<client_identity::Pair<'_>>,
) -> io::Result<ureq::Body> {
    if c.offline() {
        return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
    }
    let url = checked_url(raw)?;
    let agent = match identity {
        Some(pair) => identity_agent(c, &pair)?,
        None => agent_for(&url, c)?,
    };
    if !matches!(method, Submission::Post(..) | Submission::Stream(..)) {
        validate_remote_url(raw)?;
    }
    let auth = auth::authorization(&url, c)?;
    let otp = if url.path().ends_with("/-/npm/v1/security/advisories/bulk") {
        None
    } else {
        auth::otp(&url, c)?
    };
    let verb = match method {
        Submission::Put(_) => "PUT",
        Submission::Post(..) | Submission::Stream(..) => "POST",
        _ => "DELETE",
    };
    let content_type = match method {
        Submission::Post(_, content_type) | Submission::Stream(_, content_type, _) => content_type,
        _ => "application/json",
    };
    let mut response = match method {
        Submission::Post(..)
        | Submission::Stream(..)
        | Submission::Put(_)
        | Submission::DeleteJson(_) => {
            let mut request = match method {
                Submission::Post(..) | Submission::Stream(..) => agent.post(url.as_str()),
                Submission::DeleteJson(_) => agent.delete(url.as_str()).force_send_body(),
                _ => agent.put(url.as_str()),
            };
            request = request
                .header("content-type", content_type)
                .header("accept", "application/json");
            for (name, value) in request::headers(&url, c) {
                request = request.header(name, value);
            }
            if let Some(auth) = auth {
                request = request.header("authorization", auth);
            }
            if let Some(code) = otp {
                request = request.header("npm-otp", code);
            }
            match method {
                Submission::Stream(input, _, true) => {
                    let mut gzip =
                        flate2::read::GzEncoder::new(input, flate2::Compression::default());
                    request
                        .header("content-encoding", "gzip")
                        .send(ureq::SendBody::from_reader(&mut gzip))
                }
                Submission::Stream(input, _, false) => {
                    request.send(ureq::SendBody::from_reader(input))
                }
                Submission::Post(body, _)
                | Submission::Put(body)
                | Submission::DeleteJson(body) => request.send(body),
                Submission::Delete => unreachable!(),
            }
        }
        Submission::Delete => {
            let mut request = agent
                .delete(url.as_str())
                .header("accept", "application/json");
            for (name, value) in request::headers(&url, c) {
                request = request.header(name, value);
            }
            if let Some(auth) = auth {
                request = request.header("authorization", auth);
            }
            if let Some(code) = otp {
                request = request.header("npm-otp", code);
            }
            request.call()
        }
    }
    .map_err(|e| match e {
        ureq::Error::StatusCode(code) => Error::other(format!("E{code}: registry request failed")),
        ureq::Error::Timeout(_) => {
            Error::new(ErrorKind::TimedOut, "ETIMEDOUT: registry request timed out")
        }
        _ => Error::other("registry request failed"),
    })?;
    if response.status().is_client_error() || response.status().is_server_error() {
        return Err(errors::response(verb, &url, None, &mut response));
    }
    if !response.status().is_success() {
        return Err(Error::other("denied registry redirect"));
    }
    Ok(response.into_body())
}
/// Return whether an anonymous response can be indexed under the requested URL.
pub fn get_with_cacheability(raw: &str, c: &Config) -> io::Result<(Vec<u8>, bool)> {
    let (data, cacheable) = request_get(raw, c, false)?;
    Ok((data, cacheable && public_metadata(raw, c)?))
}

pub fn get_with_config(raw: &str, c: &Config) -> io::Result<Vec<u8>> {
    request_get(raw, c, false).map(|p| p.0)
}
/// Public tarball requests must never inherit credentials or follow redirects.
pub fn validate_remote_url(raw: &str) -> io::Result<()> {
    let url = checked_url(raw)?;
    if raw.chars().any(char::is_control)
        || raw.contains('\\')
        || url.query().is_some()
        || url.fragment().is_some()
        || (url.scheme() != "https"
            && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
    {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "EALLOWREMOTE: expected HTTPS tarball URL without credentials",
        ));
    }
    Ok(())
}
pub fn get_remote(raw: &str, c: &Config) -> io::Result<Vec<u8>> {
    get_remote_with_headers(raw, c, &[])
}

/// Allow explicit diagnostic metadata only for direct requests inside the
/// configured registry. Never derive these values from project settings.
pub fn get_remote_with_headers(
    raw: &str,
    c: &Config,
    headers: &[(&str, &str)],
) -> io::Result<Vec<u8>> {
    validate_remote_url(raw)?;
    let options = GetOptions::default();
    let extra = ExtraHeaders::Remote(headers);
    request_with_headers(raw, c, true, None, &options, extra, buffered).map(|p| p.0)
}

fn check_remote_headers(
    raw: &str,
    c: &Config,
    remote: bool,
    headers: &[(&str, &str)],
) -> io::Result<()> {
    if headers.is_empty() {
        return Ok(());
    }
    let denied = || {
        Error::new(
            ErrorKind::PermissionDenied,
            "invalid direct download metadata",
        )
    };
    let registry = c.get("registry").ok_or_else(denied)?;
    if !remote
        || c.source("registry") != Some(modpkg_config::Source::Cli)
        || c.interpolated("registry")
        || !in_registry(registry, raw)
        || raw.contains('%')
    {
        return Err(denied());
    }
    // Only public tracing and attribution fields. No cookies, credentials,
    // proxy headers, content negotiation, or transport overrides.
    for (idx, &(name, value)) in headers.iter().enumerate() {
        if !matches!(
            name,
            "npm-session"
                | "npm-scope"
                | "not-referer"
                | "traceparent"
                | "x-request-id"
                | "x-correlation-id"
        ) || value.len() > 1024
            || value.is_empty()
            || !value.bytes().all(|b| b.is_ascii_graphic())
            || value.contains("${")
            || headers[..idx].iter().any(|(key, _)| *key == name)
        {
            return Err(denied());
        }
    }
    Ok(())
}

fn request_get(raw: &str, c: &Config, remote: bool) -> io::Result<(Vec<u8>, bool)> {
    if !remote
        && (raw.ends_with("/-/whoami") || c.get("scope").is_some())
        && let Some(pair) = client_identity::scoped_get(&checked_url(raw)?, c)
    {
        let options = GetOptions::default();
        let extra = ExtraHeaders::Identity(pair);
        return request_with_headers(raw, c, false, None, &options, extra, buffered)
            .map(|(bytes, _)| (bytes, false));
    }
    get_buffered(raw, c, remote, None, &GetOptions::default())
        .map(|(bytes, policy)| (bytes, policy.cacheable))
}
/// Attach a package identifier to structured registry errors.
pub fn get_for_spec(raw: &str, c: &Config, spec: &str) -> io::Result<Vec<u8>> {
    get_buffered(raw, c, false, Some(spec), &GetOptions::default()).map(|p| p.0)
}
fn get_buffered(
    raw: &str,
    c: &Config,
    remote: bool,
    spec: Option<&str>,
    options: &GetOptions<'_>,
) -> io::Result<(Vec<u8>, metadata::CachePolicy)> {
    request_with(raw, c, remote, spec, options, buffered)
}

fn buffered(body: &mut ureq::Body) -> io::Result<Option<Vec<u8>>> {
    match body.with_config().limit(256 * 1024 * 1024).read_to_vec() {
        Ok(bytes) => Ok(Some(bytes)),
        Err(ureq::Error::Io(_) | ureq::Error::Timeout(_)) => Ok(None),
        Err(_) => Err(Error::other("failed to read registry response")),
    }
}
// None requests a retry after a buffered body read failed. A streaming
// consumer may already have emitted values, so it must never request replay.
fn request_with<T>(
    raw: &str,
    c: &Config,
    remote: bool,
    spec: Option<&str>,
    options: &GetOptions<'_>,
    consume: impl FnMut(&mut ureq::Body) -> io::Result<Option<T>>,
) -> io::Result<(T, metadata::CachePolicy)> {
    let extra = ExtraHeaders::Remote(&[]);
    request_with_headers(raw, c, remote, spec, options, extra, consume)
}

// Both pacote fetchers identify the pinned npm module, independently
// of the transport crate version.
const PACOTE_VERSION: &str = "22.0.1";

enum ExtraHeaders<'a> {
    Identity(client_identity::Pair<'a>),
    Forced(ForceAuth<'a>),
    Remote(&'a [(&'a str, &'a str)]),
    Json(Option<&'a str>),
    Search(Option<&'a str>),
}

fn request_with_headers<T>(
    raw: &str,
    c: &Config,
    remote: bool,
    spec: Option<&str>,
    options: &GetOptions<'_>,
    extra: ExtraHeaders<'_>,
    mut consume: impl FnMut(&mut ureq::Body) -> io::Result<Option<T>>,
) -> io::Result<(T, metadata::CachePolicy)> {
    let metadata_request = matches!(extra, ExtraHeaders::Json(_));
    let (headers, validator, full_json, identity, forced) = match extra {
        ExtraHeaders::Remote(headers) => (headers, None, false, None, None),
        ExtraHeaders::Search(tag) => (&[][..], tag, false, None, None),
        ExtraHeaders::Json(tag) => (&[][..], tag, !options.install_metadata, None, None),
        ExtraHeaders::Forced(value) => (&[][..], None, false, None, Some(value)),
        ExtraHeaders::Identity(pair) => (&[][..], None, false, Some(pair), None),
    };
    check_remote_headers(raw, c, remote, headers)?;
    if c.offline() {
        return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
    }
    let url = checked_url(raw)?;
    options.check()?;
    let start = std::time::Instant::now();
    let auth = if let Some(value) = &forced {
        Some(value.header()?)
    } else if remote {
        None
    } else {
        auth::authorization(&url, c)?
    };
    let read = |key, default| setting(c, key, default);
    let agent = if let Some(value) = &forced {
        isolated_agent(c, value.client()?)?
    } else if let Some(pair) = &identity {
        identity_agent(c, pair)?
    } else {
        agent_for(&url, c)?
    };
    let retries = read("fetch-retries", 2)?;
    let factor = read("fetch-retry-factor", 10)?;
    let cap = read("fetch-retry-maxtimeout", 60_000)?;
    let mut delay = read("fetch-retry-mintimeout", 10_000)?.min(cap);
    for attempt in 0..=retries {
        let mut current = url.clone();
        for hop in 0..=5 {
            options.check()?;
            let mut request = agent.get(current.as_str());
            if full_json {
                request = request.header("accept", metadata::FULL_JSON);
            } else if options.install_metadata && !remote {
                request = request.header(
                    "accept",
                    "application/vnd.npm.install-v1+json; q=1.0, application/json; q=0.8, */*",
                );
            }
            if remote {
                // Never forward credentials, registry defaults or metadata on redirects.
                if hop == 0 {
                    for &(name, value) in headers {
                        request = request.header(name, value);
                    }
                }
                let client = c
                    .launcher_node()
                    .map_or_else(|| "modpkg".to_owned(), |version| format!("node/{version}"));
                request = request
                    .header("accept-encoding", "gzip,deflate")
                    .header("connection", "keep-alive")
                    .header("user-agent", format!("pacote/{PACOTE_VERSION} {client}"))
                    .header("pacote-req-type", "tarball")
                    .header("pacote-version", PACOTE_VERSION)
                    .header("pacote-pkg-id", format!("remote:{current}"))
                    .header("accept", "*/*");
            } else if hop == 0 {
                if metadata_request && let Some(name) = metadata::package_name(&current, c) {
                    request = request
                        .header("pacote-req-type", "packument")
                        .header("pacote-version", PACOTE_VERSION)
                        .header("pacote-pkg-id", format!("registry:{name}"));
                }
                if auth.is_none()
                    && let Some(tag) = validator
                {
                    request = request.header("if-none-match", tag);
                }
                for (name, value) in request::headers(&current, c) {
                    request = request.header(name, value);
                }
            }
            // Never inherit authorization across a redirect, even on the same host.
            if hop == 0
                && let Some(header) = &auth
            {
                request = request.header("authorization", header.clone());
            }
            let mut response = match request.call() {
                Ok(response) => response,
                Err(e) => {
                    let transient = matches!(
                        e,
                        ureq::Error::StatusCode(408 | 420 | 429 | 500..=599)
                            | ureq::Error::Timeout(_)
                            | ureq::Error::ConnectionFailed
                            | ureq::Error::Io(_)
                    );
                    if transient && attempt < retries {
                        break;
                    }
                    return Err(match e {
                        ureq::Error::StatusCode(code) => {
                            Error::other(format!("E{code}: registry request failed"))
                        }
                        ureq::Error::Timeout(_) => {
                            Error::new(ErrorKind::TimedOut, "ETIMEDOUT: registry request timed out")
                        }
                        _ => Error::other("registry request failed"),
                    });
                }
            };
            options.check()?;
            let status = response.status();
            options.observe(&current, status.as_u16(), response.headers(), start);
            if status.is_client_error() || status.is_server_error() {
                if matches!(status.as_u16(), 408 | 420 | 429 | 500..=599) && attempt < retries {
                    break;
                }
                return Err(errors::response("GET", &current, spec, &mut response));
            }
            let unchanged = status == 304 && validator.is_some() && hop == 0 && auth.is_none();
            if status == 304 && !unchanged {
                return Err(Error::other("unexpected registry 304 response"));
            }
            if !unchanged && status.is_redirection() {
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| Error::other("invalid registry redirect"))?;
                let next = current
                    .join(location)
                    .map_err(|_| Error::other("invalid registry redirect"))?;
                if remote
                    || forced.is_some()
                    || identity.is_some()
                    || hop == 5
                    || url.origin() != next.origin()
                {
                    return Err(Error::new(
                        ErrorKind::PermissionDenied,
                        "denied registry redirect",
                    ));
                }
                current = checked_url(next.as_str())?;
                continue;
            }
            let cacheable = hop == 0
                && identity.is_none()
                && auth.is_none()
                && (status == 200 || unchanged)
                && metadata::cacheable(response.headers());
            let mut policy = metadata::CachePolicy::new(cacheable, response.headers());
            policy.unchanged = unchanged;
            if full_json && status == 200 {
                policy.consider_npm(response.headers());
            }
            // ureq transparently handles gzip. For deflate, discard the wire
            // Content-Length before verifying the archive against its SRI.
            let encoded = remote
                && response
                    .headers()
                    .get("content-encoding")
                    .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"deflate"));
            let mut body = response.into_body();
            if encoded {
                body = deflate::decode(body);
            }
            match consume(&mut body)? {
                Some(bytes) => return Ok((bytes, policy)),
                None if attempt < retries => break,
                None => return Err(Error::other("failed to read registry response")),
            }
        }
        std::thread::sleep(Duration::from_millis(delay));
        delay = delay.saturating_mul(factor).min(cap);
    }
    Err(Error::other("registry request failed"))
}
/// Read an integrity-pinned tarball into a private verified snapshot. Retry
/// transport interruptions only, never an integrity mismatch. Direct remote
/// URLs are anonymous and cannot follow redirects.
pub fn get_verified_archive(
    raw: &str,
    c: &Config,
    remote: bool,
    pin: &modpkg_ssri::Integrity,
) -> io::Result<(modpkg_cacache::VerifiedContent, bool)> {
    get_verified_archive_with_headers(raw, c, remote, pin, &[])
}

pub fn get_verified_archive_with_headers(
    raw: &str,
    c: &Config,
    remote: bool,
    pin: &modpkg_ssri::Integrity,
    headers: &[(&str, &str)],
) -> io::Result<(modpkg_cacache::VerifiedContent, bool)> {
    if remote {
        validate_remote_url(raw)?;
    }
    let options = GetOptions::default();
    let extra = ExtraHeaders::Remote(headers);
    request_with_headers(raw, c, remote, None, &options, extra, |body| {
        let length = body.content_length();
        let response = body.with_config().limit(256 * 1024 * 1024);
        match modpkg_cacache::VerifiedContent::from_reader(response.reader(), pin, length) {
            Ok(data) => Ok(Some(data)),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::UnexpectedEof
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::ConnectionReset
                        | ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    })
    .map(|(bytes, policy)| (bytes, policy.cacheable))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        io::{Read, Write},
        net::TcpListener,
    };
    fn settings(pairs: &[(&str, &str)]) -> Config {
        let d = tempfile::tempdir().unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), d.path().display().to_string()),
            ("PREFIX".into(), d.path().display().to_string()),
        ]);
        let cli = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::load_from(d.path(), &env, &cli, None).unwrap()
    }
    #[test]
    fn retry_numbers_must_still_fit_the_transport_counter() {
        for raw in ["-1", "0.5", "1e400", "Infinity", "0x10000000000000000"] {
            let cfg = settings(&[("fetch-retries", raw)]);
            let err = setting(&cfg, "fetch-retries", 2).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{raw}");
        }
    }
    #[test]
    fn registry_pool_accepts_npm_numeric_maxsockets() {
        let url = Url::parse("http://127.0.0.1/").unwrap();
        for raw in ["0x4", "1e1", "2.5", "-1", "Infinity"] {
            let config = settings(&[("maxsockets", raw)]);
            assert!(new_agent(&url, &config).is_ok(), "{raw}");
        }
    }
    #[test]
    fn unsupported() {
        for url in ["file:///tmp/a", "https://user:password@example.org/", "bad"] {
            assert_eq!(get(url).unwrap_err().kind(), ErrorKind::InvalidInput);
        }
    }
    #[test]
    fn scoped_registry_prefixes_and_default_urls() {
        let c = settings(&[
            (
                "@team:registry",
                "https://private.example:7443/tenant/packages",
            ),
            ("//private.example:7443/tenant/packages/:_authToken", "team"),
            ("//private.example:7443/other/:_authToken", "sibling"),
            ("//registry.npmjs.org/:_authToken", "root"),
        ]);
        let default = endpoint(c.registry_for("demo"), "demo").unwrap();
        assert_eq!(default.as_str(), "https://registry.npmjs.org/demo");
        let path = "-/package/@team%2fdemo/dist-tags";
        let scoped = endpoint(c.registry_for("@team/demo"), path).unwrap();
        assert_eq!(
            scoped.as_str(),
            "https://private.example:7443/tenant/packages/-/package/@team%2fdemo/dist-tags"
        );
        assert_eq!(
            auth::authorization(&scoped, &c).unwrap().unwrap(),
            "Bearer team"
        );
        assert_eq!(
            auth::authorization(&default, &c).unwrap().unwrap(),
            "Bearer root"
        );
        for raw in [
            "https://private.example:7443/tenant/packages-2/data",
            "https://private.example:7443/tenant/package",
            "https://private.example/tenant/packages/data",
            "https://registry.npmjs.org.example/demo",
        ] {
            assert!(public_metadata(raw, &c).unwrap());
        }
        for bad in [
            "../other",
            "%2e%2e/other",
            "foo/..",
            "//other.invalid/data",
            "data?view=1",
            "bad#id",
        ] {
            assert!(endpoint(c.registry_for("@team/demo"), bad).is_err());
        }
        for bad in [
            "https://alice:password@private.example/",
            "file:///tmp/local",
            "https://private.example/?token=demo",
            "https://private.example/#fragment",
        ] {
            assert_eq!(endpoint(bad, path).unwrap_err(), "Invalid registry URL");
        }
    }
    #[test]
    fn otp_requires_an_explicit_bound_registry() {
        let c = settings(&[
            ("registry", "https://registry.example/team"),
            ("otp", "123456"),
        ]);
        let target = Url::parse("https://registry.example/team/-/stage").unwrap();
        let header = auth::otp(&target, &c).unwrap().unwrap();
        assert!(header.is_sensitive());
        assert_eq!(header, "123456");
        for wrong in [
            "https://registry.example/teams/-/stage",
            "https://registry.example:8443/team/-/stage",
            "https://other.example/team/-/stage",
            "http://registry.example/team/-/stage",
        ] {
            let err = auth::otp(&Url::parse(wrong).unwrap(), &c).unwrap_err();
            assert!(!err.to_string().contains("123456"));
        }
        assert!(auth::otp(&target, &settings(&[("otp", "123456")])).is_err());
        let c = settings(&[
            ("registry", "https://registry.example/team"),
            ("otp", "bad code"),
        ]);
        assert!(auth::otp(&target, &c).is_err());
    }
    #[test]
    fn scoped_auth() {
        let c = settings(&[
            ("//reg.example/:_authToken", "root-token"),
            ("//reg.example/team/:_authToken", "team-token"),
            ("//reg.example/basic:username", "alice"),
            ("//reg.example/basic:_password", "cHc="),
        ]);
        let header = |s: &str| auth::authorization(&Url::parse(s).unwrap(), &c);
        let token = header("https://reg.example/team/pkg").unwrap().unwrap();
        assert!(token.is_sensitive());
        assert_eq!(token, "Bearer team-token");
        assert_eq!(
            header("https://reg.example/teammate").unwrap().unwrap(),
            "Bearer root-token"
        );
        assert_eq!(
            header("https://reg.example/basic/pkg").unwrap().unwrap(),
            "Basic YWxpY2U6cHc="
        );
        assert!(header("https://reg.example.evil.test/").unwrap().is_none());
        assert!(
            header("https://reg.example:4443/team/pkg")
                .unwrap()
                .is_none()
        );
        assert!(header("http://reg.example/team/pkg").is_err());
        assert!(!public_metadata("https://reg.example/team/pkg", &c).unwrap());
        assert!(!public_metadata("https://other.example/pkg?token=secret", &c).unwrap());
    }
    #[test]
    fn tls_settings_do_not_cross_configurations() {
        let url = Url::parse("https://registry.example/a").unwrap();
        let first = settings(&[]);
        agent_for(&url, &first).unwrap();
        let other = settings(&[("cafile", "missing.pem")]);
        assert!(agent_for(&url, &other).is_err());
        agent_for(&url, &first.clone()).unwrap();
    }
    #[test]
    fn retry_truncated_idempotent_response() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/pkg", server.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for body in ["part", "complete"] {
                let (mut conn, _) = server.accept().unwrap();
                let mut buf = Vec::new();
                while !buf.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    conn.read_exact(&mut byte).unwrap();
                    buf.push(byte[0]);
                }
                write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
        });
        let c = settings(&[
            ("fetch-retries", "1"),
            ("fetch-retry-mintimeout", "0"),
            ("fetch-timeout", "2000"),
        ]);
        assert_eq!(get_with_config(&url, &c).unwrap(), b"complete");
        worker.join().unwrap();
    }
    #[test]
    fn retries_and_redirects() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/pkg", server.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            for status in [
                "503 Unavailable",
                "302 Found\r\nLocation: /v2",
                "200 OK",
                "302 Found\r\nLocation: https://other.example/",
            ] {
                let (mut conn, _) = server.accept().unwrap();
                let mut buf = [0; 2048];
                let mut n = 0;
                while !buf[..n].ends_with(b"\r\n\r\n") {
                    let count = conn.read(&mut buf[n..]).unwrap();
                    assert!(count > 0);
                    n += count;
                }
                write!(
                    conn,
                    "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                )
                .unwrap();
            }
        });
        let c = settings(&[
            ("fetch-retry-mintimeout", "1"),
            ("fetch-retries", "1"),
            ("fetch-timeout", "2000"),
        ]);
        assert_eq!(get_with_config(&url, &c).unwrap(), b"ok");
        assert_eq!(
            get_with_config(&url, &c).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        thread.join().unwrap();
    }
}
