//! GitHost.fromManifest and unknownHostedUrl in hosted-git-info/lib/index.js.
use crate::{GitHost, from_url};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repository {
    Hosted(GitHost),
    Other(String),
}

pub fn from_manifest(manifest: &Value) -> Result<Option<Repository>, &'static str> {
    let Some(fields) = manifest.as_object() else {
        return Ok(None);
    };
    let repo = fields.get("repository").ok_or("no repository")?;
    let raw = repo
        .as_str()
        .or_else(|| repo["url"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or("no repository")?;
    if let Some(info) = from_url(raw.strip_prefix("git+").unwrap_or(raw)) {
        return Ok(Some(Repository::Hosted(info)));
    }
    let Ok(url) = url::Url::parse(raw) else {
        return Ok(None);
    };
    let Some(host) = url.host_str() else {
        return Ok(None);
    };
    let scheme = if url.scheme() == "git+http" {
        "http"
    } else {
        "https"
    };
    let path = url.path().strip_suffix(".git").unwrap_or(url.path());
    let clean = format!("{scheme}://{host}{path}");
    Ok(Some(
        from_url(&clean)
            .map(Repository::Hosted)
            .unwrap_or(Repository::Other(clean)),
    ))
}
