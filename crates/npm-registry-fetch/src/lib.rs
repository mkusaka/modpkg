//! Public registry GET subset of npm-registry-fetch.
use std::{
    io::{self, Error, ErrorKind},
    time::Duration,
};
pub fn get(raw: &str) -> io::Result<Vec<u8>> {
    let url = url::Url::parse(raw)
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "invalid registry URL"))?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "unsupported registry URL",
        ));
    }
    let mut cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .max_redirects(5);
    if matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        cfg = cfg.proxy(None);
    }
    let agent: ureq::Agent = cfg.build().into();
    let mut response = agent.get(url.as_str()).call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => Error::other(format!("E{code}: registry request failed")),
        _ => Error::other("registry request failed"),
    })?;
    response
        .body_mut()
        .with_config()
        .limit(256 * 1024 * 1024)
        .read_to_vec()
        .map_err(Error::other)
}
#[cfg(test)]
mod tests {
    #[test]
    fn unsupported() {
        for url in ["file:///tmp/a", "https://user:password@example.org/", "bad"] {
            assert_eq!(
                super::get(url).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput
            )
        }
    }
}
