//! Scoped username/password support from @npmcli/config. This API is only
//! for explicit user-level edits. It does not select registries or send auth.
use crate::{Config, Env, Source, nerf_dart};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io;
use url::Url;

// Do not derive Debug or Serialize: both fields and encoded forms are secrets.
pub struct BasicCredentials {
    pub username: String,
    pub password: String,
    pub email: Option<String>,
}

impl BasicCredentials {
    pub fn auth(&self) -> String {
        STANDARD.encode(format!("{}:{}", self.username, self.password))
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid registry or basic credentials",
    )
}

fn scope(registry: &str) -> io::Result<String> {
    let url = Url::parse(registry).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().ends_with('/')
        || url.as_str() != registry
    {
        return Err(invalid());
    }
    nerf_dart(registry).map_err(|_| invalid())
}

impl Config {
    /// Remove the selected user's credentials from this in-memory config.
    /// A caller that also needs to persist edits must do so explicitly.
    /// Project, environment and other registries' values are left alone.
    pub fn clear_user_credentials(&mut self, registry: &str) -> io::Result<()> {
        let prefix = scope(registry)?;
        let is_default = self.get("registry") == Some(registry);
        let Some(user) = self.layers.get_mut(&Source::User) else {
            return Ok(());
        };
        let before = user.len();
        if is_default {
            for name in [
                "-authtoken",
                "_authToken",
                "_authtoken",
                "_auth",
                "_password",
                "username",
            ] {
                user.remove(name);
            }
        }
        for field in [
            "_authToken",
            "_auth",
            "_password",
            "username",
            "email",
            "certfile",
            "keyfile",
        ] {
            user.remove(&format!("{prefix}:{field}"));
        }
        if user.len() != before {
            self.session = std::sync::Arc::new(());
        }
        Ok(())
    }

    /// Read the exact user-level scope. A token takes precedence over basic
    /// credentials. Never combine a username and password from different layers.
    pub fn basic_credentials(&self, registry: &str) -> io::Result<Option<BasicCredentials>> {
        let scope = scope(registry)?;
        let Some(user) = self.layers.get(&Source::User) else {
            return Ok(None);
        };
        let value = |field: &str| {
            user.get(&format!("{scope}:{field}"))
                .and_then(|items| items.last())
                .filter(|s| !s.is_empty())
        };
        if value("_authToken").is_some() {
            return Ok(None);
        }
        let (Some(username), Some(encoded)) = (value("username"), value("_password")) else {
            return Ok(None);
        };
        let password = String::from_utf8(STANDARD.decode(encoded).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        Ok(Some(BasicCredentials {
            username: username.clone(),
            password,
            email: value("email").cloned(),
        }))
    }

    /// Persist only this scope, preserving existing email when omitted.
    /// npm stores the password as base64, which is reversible.
    pub fn save_basic_credentials(
        &mut self,
        registry: &str,
        credentials: &BasicCredentials,
    ) -> io::Result<()> {
        let scope = scope(registry)?;
        let literal = |s: &str| {
            !s.trim().is_empty()
                && s.trim() == s
                && !s.contains("${")
                && !s.chars().any(char::is_control)
        };
        if credentials.username.contains(':')
            || !literal(&credentials.username)
            || credentials.password.is_empty()
            || credentials.email.as_deref().is_some_and(|s| !literal(s))
        {
            return Err(invalid());
        }
        let mut changes = Env::from([
            (format!("{scope}:username"), credentials.username.clone()),
            (
                format!("{scope}:_password"),
                STANDARD.encode(&credentials.password),
            ),
            (format!("{scope}:_authToken"), String::new()),
            (format!("{scope}:_auth"), String::new()),
            (format!("{scope}:always-auth"), String::new()),
        ]);
        if let Some(email) = &credentials.email {
            changes.insert(format!("{scope}:email"), email.clone());
        }
        self.save(Source::User, &changes)?;
        let user = self.layers.entry(Source::User).or_default();
        for (key, value) in changes {
            if value.is_empty() {
                user.remove(&key);
            } else {
                user.insert(key, vec![value]);
            }
        }
        self.session = std::sync::Arc::new(());
        Ok(())
    }
}
