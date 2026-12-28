//! Isolated transport for npm trusted publishing. Never follow a redirect,
//! inherit registry credentials on the issuer request or persist a response.
use modpkg_config::oidc::{
    ci::{Failure, Transport},
    publish::VisibilityError,
};
use serde_json::Value;
use std::time::Duration;
use ureq::http::HeaderValue;
use url::Url;

pub const REGISTRY: &str = "https://registry.npmjs.org/";

#[derive(Default)]
pub struct Npm {
    verbose: bool,
    silly: bool,
}

impl Npm {
    pub fn new(level: Option<&str>) -> Self {
        Self {
            verbose: matches!(level, Some("verbose" | "silly")),
            silly: level == Some("silly"),
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .into()
}

fn bearer(token: &str) -> Option<HeaderValue> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
    value.set_sensitive(true);
    Some(value)
}

fn trusted(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn issuer(url: &Url) -> bool {
    trusted(url)
        && url.host_str().is_some_and(|host| {
            host == "token.actions.githubusercontent.com"
                || host.ends_with(".actions.githubusercontent.com")
        })
        && url
            .query_pairs()
            .filter(|(key, _)| key == "audience")
            .map(|(_, value)| value)
            .eq(["npm:registry.npmjs.org"])
}

fn signing_issuer(raw: &str) -> Option<Url> {
    let mut url = Url::parse(raw).ok()?;
    if !trusted(&url)
        || !matches!(
            url.host_str(),
            Some("pipelines.actions.githubusercontent.com" | "token.actions.githubusercontent.com")
        )
        || url
            .query_pairs()
            .any(|(key, _)| key.eq_ignore_ascii_case("audience"))
    {
        return None;
    }
    url.query_pairs_mut().append_pair("audience", "sigstore");
    Some(url)
}

/// The Sigstore identity is distinct from the registry exchange identity.
/// This client uses only the fixed Actions origins and refuses redirects.
pub fn github_signing_identity(raw: &str, authorization: &str) -> Option<String> {
    let url = signing_issuer(raw)?;
    let value = read(
        agent()
            .get(url.as_str())
            .header("Accept", "application/json")
            .header("Authorization", bearer(authorization)?)
            .call()
            .ok()?,
    )?;
    value["value"]
        .as_str()
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
}

fn read(mut response: ureq::http::Response<ureq::Body>) -> Option<Value> {
    if !response.status().is_success() {
        return None;
    }
    let data = response
        .body_mut()
        .with_config()
        .limit(128 * 1024)
        .read_to_vec()
        .ok()?;
    serde_json::from_slice(&data).ok()
}

impl Transport for Npm {
    fn check_issuer(&self, url: &Url) -> Result<(), Failure> {
        issuer(url).then_some(()).ok_or(Failure::Rejected)
    }

    fn github(&self, url: &Url, authorization: &str) -> Option<Value> {
        if !issuer(url) {
            return None;
        }
        read(
            agent()
                .get(url.as_str())
                .header("Accept", "application/json")
                .header("Authorization", bearer(authorization)?)
                .call()
                .ok()?,
        )
    }

    fn exchange(&self, url: &Url, identity: &str) -> Result<Value, Failure> {
        if !trusted(url)
            || url.host_str() != Some("registry.npmjs.org")
            || !url
                .path()
                .starts_with("/-/npm/v1/oidc/token/exchange/package/")
            || url.query().is_some()
        {
            return Err(Failure::Unknown);
        }
        let response = agent()
            .post(url.as_str())
            .header("Accept", "application/json")
            .header("Authorization", bearer(identity).ok_or(Failure::Unknown)?)
            .send(&[] as &[u8])
            .map_err(|_| Failure::Unknown)?;
        read(response).ok_or(Failure::Unknown)
    }

    fn visibility(&self, registry: &Url, package: &str) -> Result<bool, VisibilityError> {
        if registry.as_str() != REGISTRY {
            return Err(VisibilityError::Unknown);
        }
        let name = package.replace('/', "%2f");
        let url = registry
            .join(&format!("-/package/{name}/visibility"))
            .map_err(|_| VisibilityError::Unknown)?;
        let response = agent()
            .get(url.as_str())
            .header("Accept", "application/json")
            .call()
            .map_err(|_| VisibilityError::Unknown)?;
        read(response)
            .and_then(|value| value["public"].as_bool())
            .ok_or(VisibilityError::Unknown)
    }

    fn log(&self, level: &str, message: &str) {
        if (level == "silly" && self.silly) || (level == "verbose" && self.verbose) {
            eprintln!("mod {level} oidc {message}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_only_the_actions_issuer_and_expected_audience() {
        let correct =
            "https://pipelines.actions.githubusercontent.com/id?audience=npm%3Aregistry.npmjs.org";
        assert!(issuer(&Url::parse(correct).unwrap()));
        for raw in [
            correct.replace("https:", "http:"),
            correct.replace("pipelines.", "notactions-"),
            correct.replace(".com/", ".com.example/"),
            correct.replace(".com/", ".com:9443/"),
            correct.replace("npmjs.org", "example.com"),
            format!("{correct}&audience=other"),
        ] {
            assert!(!issuer(&Url::parse(&raw).unwrap()));
        }
        assert!(bearer("test-only").unwrap().is_sensitive());
        assert!(bearer("bad\nvalue").is_none());
    }

    #[test]
    fn sigstore_request_is_separate_and_rejects_ambiguous_audiences() {
        let source = "https://pipelines.actions.githubusercontent.com/id?api-version=1";
        let url = signing_issuer(source).unwrap();
        assert_eq!(url.as_str(), format!("{source}&audience=sigstore"));
        assert!(!issuer(&url));
        for raw in [
            format!("{source}&audience=sigstore"),
            format!("{source}&%61udience=npm"),
            source.replace("https:", "http:"),
            source.replace(".com/", ".com.example/"),
            source.replace("pipelines.", "unrelated."),
            source.replace(".com/", ".com:9443/"),
            source.replace("https://", "https://user@"),
            format!("{source}#fragment"),
        ] {
            assert!(signing_issuer(&raw).is_none());
        }
    }

    #[test]
    fn no_request_to_a_custom_registry_or_unrelated_path() {
        let transport = Npm::default();
        for raw in [
            "https://example.invalid/-/npm/v1/oidc/token/exchange/package/example",
            "https://registry.npmjs.org/-/unrelated",
            "https://registry.npmjs.org@other.invalid/-/npm/v1/oidc/token/exchange/package/name",
        ] {
            assert!(
                transport
                    .exchange(&Url::parse(raw).unwrap(), "fixture")
                    .is_err()
            );
        }
    }
}
