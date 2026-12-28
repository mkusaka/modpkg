//! Anonymous transport for npm-profile web login. Neither the initial POST nor
//! a subsequent poll may send a pre-existing registry token or follow a redirect.
use super::{agent_for, checked_url};
use modpkg_config::Config;
use std::io::{Error, ErrorKind, Result};
pub enum Response {
    Complete(Vec<u8>),
    Pending(u64),
    UnexpectedStatus(u16),
}
pub fn request(raw: &str, config: &Config, start: bool) -> Result<Response> {
    if config.offline() {
        return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
    }
    let url = checked_url(raw)?;
    if url.scheme() != "https" {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "Web login requires HTTPS",
        ));
    }
    let agent = agent_for(&url, config)?;
    let mut response = if start {
        agent
            .post(url.as_str())
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .send("{}")
    } else {
        agent
            .get(url.as_str())
            .header("accept", "application/json")
            .call()
    }
    .map_err(|_| Error::other("ELOGIN: registry login request failed"))?;
    match response.status().as_u16() {
        200 => response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_vec()
            .map(Response::Complete)
            .map_err(|_| Error::other("invalid registry login response")),
        202 if !start => Ok(Response::Pending(
            response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(1)
                .clamp(1, 30),
        )),
        status => Ok(Response::UnexpectedStatus(status)),
    }
}

/// npm-profile loginCouch. Send one explicitly prompted login to the
/// checked HTTPS endpoint. Never attach the previous token or follow a
/// redirect. The registry response is private, even on failure.
pub fn legacy(
    registry: &url::Url,
    config: &Config,
    username: &str,
    password: &str,
    date: &str,
) -> std::result::Result<String, String> {
    if config.offline() {
        return Err("ENOTCACHED: login requires network access".into());
    }
    if registry.scheme() != "https"
        || username.is_empty()
        || username.len() > 214
        || username
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        || username.contains(['/', '\\', ':'])
        || password.is_empty()
    {
        return Err("ELOGIN: invalid login parameters".into());
    }
    let mut url = super::endpoint(registry.as_str(), "-/user/")?;
    let id = format!("org.couchdb.user:{username}");
    url.path_segments_mut()
        .map_err(|_| "ELOGIN: invalid registry")?
        .pop_if_empty()
        .push(&id);
    let body = serde_json::json!({
        "_id":id, "name":username, "password":password, "type":"user",
        "roles":[], "date":date
    });
    let unavailable = "ELOGIN: registry login request failed";
    let agent = super::isolated_agent(config, None).map_err(|_| unavailable)?;
    let mut response = agent
        .put(url.as_str())
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .send(body.to_string().as_bytes())
        .map_err(|_| unavailable)?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        return Err(format!("{unavailable} with HTTP {status}"));
    }
    let invalid = "ELOGIN: invalid registry login response";
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|_| invalid)?;
    let reply: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
    reply["token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| invalid.to_owned())
}
