//! Explicit authenticated GET with a single, caller-provided OTP prompt.
//! Ordinary metadata requests never prompt, send passcodes, or inherit a
//! prompted code. Each exchange is restricted to one selected HTTPS URL.
use super::{Config, agent_for, auth, checked_url, errors};
use std::io::{self, Error, ErrorKind};
use ureq::{
    Body,
    http::{HeaderMap, Response},
};
use url::Url;

pub fn get_with_otp_prompt(
    raw: &str,
    config: &Config,
    prompt: impl FnOnce() -> io::Result<Option<String>>,
) -> io::Result<Vec<u8>> {
    let url = checked_url(raw)?;
    exchange(&url, config, prompt, |headers| {
        let mut req = agent_for(&url, config)?.get(url.as_str());
        for (key, value) in headers.iter() {
            req = req.header(key.clone(), value.clone());
        }
        req.call()
            .map_err(|_| Error::other("registry request failed"))
    })
}

/// Retry a profile change once, only after an explicit registry OTP challenge.
pub fn post_profile_with_otp_prompt(
    raw: &str,
    config: &Config,
    payload: &[u8],
    prompt: impl FnOnce() -> io::Result<Option<String>>,
) -> io::Result<Vec<u8>> {
    let url = checked_url(raw)?;
    let registry = config
        .get("registry")
        .ok_or_else(|| Error::other("missing registry"))?;
    let target = super::endpoint(registry, "-/npm/v1/user").map_err(Error::other)?;
    if url != target || auth::authorization(&url, config)?.is_none() {
        return Err(Error::other("unauthorized profile change"));
    }
    challenge("POST", &url, config, prompt, |headers| {
        let mut req = agent_for(&url, config)?
            .post(url.as_str())
            .header("content-type", "application/json")
            .header("accept", "application/json");
        for (key, value) in headers {
            req = req.header(key.clone(), value.clone());
        }
        req.send(payload)
            .map_err(|_| Error::other("registry request failed"))
    })
}

fn exchange(
    url: &Url,
    config: &Config,
    prompt: impl FnOnce() -> io::Result<Option<String>>,
    send: impl FnMut(&HeaderMap) -> io::Result<Response<Body>>,
) -> io::Result<Vec<u8>> {
    challenge("GET", url, config, prompt, send)
}

fn challenge(
    method: &'static str,
    url: &Url,
    config: &Config,
    prompt: impl FnOnce() -> io::Result<Option<String>>,
    mut send: impl FnMut(&HeaderMap) -> io::Result<Response<Body>>,
) -> io::Result<Vec<u8>> {
    if config.offline() {
        return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
    }
    auth::check_otp_scope(url, config)?;
    let mut headers = HeaderMap::new();
    if let Some(value) = auth::authorization(url, config)? {
        headers.insert("authorization", value);
    }
    if let Some(value) = auth::otp(url, config)? {
        headers.insert("npm-otp", value);
    }
    let mut prompt = Some(prompt);
    loop {
        let mut response = send(&headers)?;
        if response.status().is_success() {
            return response
                .body_mut()
                .with_config()
                .limit(256 * 1024 * 1024)
                .read_to_vec()
                .map_err(|_| Error::other("failed to read registry response"));
        }
        if response.status().is_redirection() {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "denied registry redirect",
            ));
        }
        let error = errors::response(method, url, None, &mut response);
        if !matches!(error.get_ref().and_then(|e|e.downcast_ref::<errors::HttpError>()),Some(http) if http.code=="EOTP")
        {
            return Err(error);
        }
        let Some(code) = prompt
            .take()
            .and_then(|ask| ask().ok().flatten())
            .and_then(|s| auth::otp_value(&s).ok())
        else {
            return Err(error);
        };
        headers.insert("npm-otp", code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const REGISTRY: &str = "https://registry.invalid/here/";
    fn config(otp: Option<&str>) -> Config {
        let tmp = tempfile::tempdir().unwrap();
        let mut opts = BTreeMap::from([
            ("registry".into(), REGISTRY.into()),
            (
                "//registry.invalid/here/:_authToken".into(),
                "fixture-token".into(),
            ),
        ]);
        if let Some(value) = otp {
            opts.insert("otp".into(), value.into());
        }
        Config::load_from(tmp.path(), &BTreeMap::new(), &opts, None).unwrap()
    }
    fn url() -> Url {
        Url::parse(REGISTRY).unwrap().join("otplease").unwrap()
    }
    fn response(status: u16) -> Response<Body> {
        Response::builder()
            .status(status)
            .header("www-authenticate", "otp")
            .body(Body::builder().data(br#"{"ok":"this is fine"}"#.to_vec()))
            .unwrap()
    }
    #[test]
    fn explicit_otp() {
        let bytes = exchange(
            &url(),
            &config(Some("694201")),
            || panic!("unexpected prompt"),
            |headers| {
                assert_eq!(headers["authorization"], "Bearer fixture-token");
                assert!(headers["authorization"].is_sensitive());
                assert_eq!(headers["npm-otp"], "694201");
                assert!(headers["npm-otp"].is_sensitive());
                Ok(response(200))
            },
        )
        .unwrap();
        assert_eq!(bytes, br#"{"ok":"this is fine"}"#);
    }
    #[test]
    fn otp_challenge() {
        for first in [None, Some("98765")] {
            let mut round = 0;
            let bytes = exchange(
                &url(),
                &config(first),
                || Ok(Some("12345".into())),
                |headers| {
                    round += 1;
                    let wanted = if round == 1 { first } else { Some("12345") };
                    assert_eq!(
                        headers.get_all("npm-otp").iter().count(),
                        usize::from(wanted.is_some())
                    );
                    assert_eq!(headers.get("npm-otp").map(|h| h.to_str().unwrap()), wanted);
                    Ok(response(if round == 1 { 401 } else { 200 }))
                },
            )
            .unwrap();
            assert_eq!(round, 2);
            assert_eq!(bytes, br#"{"ok":"this is fine"}"#);
        }
    }
    #[test]
    fn cancelled_or_failed_prompt() {
        for answer in [
            Err(Error::other("private prompt failure")),
            Ok(None),
            Ok(Some("".into())),
            Ok(Some("bad\nheader".into())),
        ] {
            let mut count = 0;
            let error = exchange(
                &url(),
                &config(None),
                || answer,
                |_| {
                    count += 1;
                    Ok(response(401))
                },
            )
            .unwrap_err();
            assert_eq!(count, 1);
            assert_eq!(error.to_string(), "EOTP: registry request failed");
        }
    }
    #[test]
    fn reject_repeated_challenge_and_wrong_origin() {
        let cfg = config(None);
        let mut count = 0;
        let error = exchange(
            &url(),
            &cfg,
            || Ok(Some("12345".into())),
            |_| {
                count += 1;
                Ok(response(401))
            },
        )
        .unwrap_err();
        assert_eq!(count, 2);
        assert_eq!(error.to_string(), "EOTP: registry request failed");
        for raw in [
            "https://registry.invalid/other",
            "http://registry.invalid/here/",
            "https://other.invalid/here/",
            "https://registry.invalid/here/?x",
        ] {
            assert_eq!(
                exchange(&Url::parse(raw).unwrap(), &cfg, || panic!(), |_| panic!())
                    .unwrap_err()
                    .kind(),
                ErrorKind::PermissionDenied
            );
        }
        assert_eq!(
            exchange(&url(), &cfg, || panic!(), |_| Ok(response(302)))
                .unwrap_err()
                .kind(),
            ErrorKind::PermissionDenied
        );
    }
}
