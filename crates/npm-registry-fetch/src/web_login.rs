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
