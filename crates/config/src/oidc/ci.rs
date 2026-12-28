//! npm/cli lib/utils/oidc.js. Bind each exchange to an authorized package.
//! Neither CI credentials nor exchange responses belong in diagnostics.
use super::publish::{PublishSource, Publisher, VisibilityError};
use super::{Identity, Provider};
use crate::Config;
use serde_json::Value;
use url::Url;

pub trait Transport {
    /// Validate a prepared request without performing I/O or reading a credential.
    fn check_issuer(&self, _url: &Url) -> Result<(), Failure> {
        Ok(())
    }

    fn github(&self, url: &Url, authorization: &str) -> Option<Value>;
    fn exchange(&self, url: &Url, identity: &str) -> Result<Value, Failure>;
    fn visibility(&self, registry: &Url, package: &str) -> Result<bool, VisibilityError>;
    fn log(&self, level: &str, message: &str);
}

pub enum Failure {
    Unknown,
    Rejected,
}

pub struct Ci<T> {
    provider: Provider,
    token: Option<String>,
    github: Option<(String, String)>,
    sigstore: bool,
    transport: T,
}

impl<T: Transport> Ci<T> {
    fn github_url(&self, raw: &str, audience: &str) -> Option<Url> {
        let mut url = match Url::parse(raw) {
            Ok(url)
                if url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none()
                    && !url.query_pairs().any(|(k, _)| k == "audience") =>
            {
                url
            }
            _ => {
                self.transport
                    .log("verbose", "Failure with message: Invalid URL");
                return None;
            }
        };
        url.query_pairs_mut().append_pair("audience", audience);
        if let Err(error) = self.transport.check_issuer(&url) {
            let message = match error {
                Failure::Unknown => "Failure with message: Unknown error",
                Failure::Rejected => "Failure with message: Invalid URL",
            };
            self.transport.log("verbose", message);
            return None;
        }
        Some(url)
    }

    pub fn detect(get: impl Fn(&str) -> Option<String>, transport: T) -> Option<Self> {
        let read = |key| get(key).filter(|value| !value.is_empty());
        let github = read("GITHUB_ACTIONS").is_some();
        let gitlab = read("GITLAB_CI").is_some();
        if !github && !gitlab && read("CIRCLECI").is_none() {
            return None;
        }
        let token = read("NPM_ID_TOKEN");
        let mut request = None;
        let provider = if github {
            if token.is_none() {
                request = read("ACTIONS_ID_TOKEN_REQUEST_URL")
                    .zip(read("ACTIONS_ID_TOKEN_REQUEST_TOKEN"));
                if request.is_none() {
                    transport.log(
                        "silly",
                        "Skipped because incorrect permissions for id-token within GitHub workflow",
                    );
                    return None;
                }
            }
            Provider::Github {
                request_permitted: request.is_some(),
            }
        } else {
            if token.is_none() {
                transport.log("silly", "Skipped because no id_token available");
                return None;
            }
            if gitlab {
                Provider::Gitlab
            } else {
                Provider::Circle
            }
        };
        Some(Self {
            provider,
            token,
            github: request,
            sigstore: gitlab && read("SIGSTORE_ID_TOKEN").is_some(),
            transport,
        })
    }
}

struct Scoped<'a, T> {
    ci: &'a Ci<T>,
    registry: Url,
    package: &'a str,
    endpoint: Url,
}

impl<T: Transport> PublishSource for Ci<T> {
    fn preview(&self, registry: &str) {
        let Some(registry) = Url::parse(registry).ok().filter(|url| {
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path() == "/"
        }) else {
            self.transport
                .log("verbose", "Skipping unsupported registry in dry run");
            return;
        };
        if let Some((raw, _)) = &self.github {
            let Some(host) = registry.host_str() else {
                return;
            };
            if self.github_url(raw, &format!("npm:{host}")).is_none() {
                return;
            }
        }
        self.transport.log(
            "verbose",
            "Checked local OIDC configuration without requesting a token (dry-run)",
        );
    }

    fn identity(&self) -> Identity<'_> {
        Identity {
            provider: self.provider,
            token: self.token.as_deref(),
        }
    }

    fn publisher<'a>(
        &'a self,
        registry: &'a str,
        name: &'a str,
        config: &'a Config,
    ) -> Result<Box<dyn Publisher + 'a>, String> {
        let invalid = "EREGISTRY: invalid identity exchange destination";
        let base = Url::parse(registry).map_err(|_| invalid)?;
        if config.offline()
            || base.scheme() != "https"
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || base.path() != "/"
        {
            return Err(invalid.into());
        }
        let part = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-~".contains(&c))
        };
        let escaped = match name.split_once('/') {
            Some((scope, pkg)) if scope.strip_prefix('@').is_some_and(part) && part(pkg) => {
                format!("{scope}%2f{pkg}")
            }
            None if part(name) => name.to_owned(),
            _ => return Err("EINVALIDPACKAGENAME".into()),
        };
        let endpoint = base
            .join(&format!("-/npm/v1/oidc/token/exchange/package/{escaped}"))
            .map_err(|_| invalid)?;
        Ok(Box::new(Scoped {
            ci: self,
            registry: base,
            package: name,
            endpoint,
        }))
    }

    fn sigstore_available(&self) -> bool {
        self.sigstore
    }
}

fn token(body: &Value, key: &str) -> Option<String> {
    body[key]
        .as_str()
        .filter(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_graphic()))
        .map(str::to_owned)
}

impl<T: Transport> Publisher for Scoped<'_, T> {
    fn request(&self, audience: &str) -> Option<String> {
        let (raw, auth) = self.ci.github.as_ref()?;
        let url = self.ci.github_url(raw, audience)?;
        let Some(body) = self.ci.transport.github(&url, auth) else {
            self.verbose("Failed to fetch id_token from GitHub: received an invalid response");
            return None;
        };
        let id = token(&body, "value");
        if id.is_none() {
            self.verbose("Failed to fetch id_token from GitHub: missing value");
        }
        id
    }

    fn exchange(&self, identity: &str) -> std::io::Result<Option<String>> {
        match self.ci.transport.exchange(&self.endpoint, identity) {
            Ok(body) => {
                let result = token(&body, "token");
                if result.is_none() {
                    self.verbose(
                        "Failed because token exchange was missing the token in the response body",
                    );
                }
                Ok(result)
            }
            Err(error) => {
                let message = match error {
                    Failure::Unknown => "Unknown error",
                    Failure::Rejected => "oidc token exchange failed",
                };
                self.verbose(&format!(
                    "Failed token exchange request with body message: {message}"
                ));
                Ok(None)
            }
        }
    }

    fn visibility(&self) -> Result<bool, VisibilityError> {
        self.ci.transport.visibility(&self.registry, self.package)
    }

    fn verbose(&self, message: &str) {
        self.ci.transport.log("verbose", message);
    }
}

#[cfg(test)]
mod tests;
