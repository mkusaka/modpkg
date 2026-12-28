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

// In-memory, per-registry settings. Do not derive Debug or Serialize.
#[derive(Default)]
pub struct RegistryCredentials {
    pub token: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub email: Option<String>,
    pub certfile: Option<String>,
    pub keyfile: Option<String>,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid registry or basic credentials",
    )
}

pub(crate) fn scope(registry: &str) -> io::Result<String> {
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

impl Config {
    /// Read just one HTTPS scope in the user layer. Never look at parent
    /// paths or load certificate contents. A client identity can accompany
    /// either a token or a username/password pair.
    pub fn user_credentials(&self, registry: &str) -> io::Result<RegistryCredentials> {
        let prefix = scope(registry)?;
        let field = |key: &str| {
            self.layers
                .get(&Source::User)?
                .get(&format!("{prefix}:{key}"))?
                .last()
                .filter(|s| !s.is_empty())
                .cloned()
        };
        let mut result = RegistryCredentials {
            token: field("_authToken"),
            email: field("email"),
            ..Default::default()
        };
        if let (Some(cert), Some(key)) = (field("certfile"), field("keyfile")) {
            result.certfile = Some(cert);
            result.keyfile = Some(key);
        }
        if result.token.is_none() {
            if let Some(basic) = self.basic_credentials(registry)? {
                result.username = Some(basic.username);
                result.password = Some(basic.password);
            } else if let Some(auth) = field("_auth") {
                let bytes = STANDARD.decode(auth).map_err(|_| invalid())?;
                let pair = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
                let (name, password) = pair.split_once(':').ok_or_else(invalid)?;
                result.username = Some(name.to_owned());
                result.password = Some(password.to_owned());
            }
        }
        Ok(result)
    }

    /// Replace only the selected in-memory scope. Validate the complete
    /// proposal before clearing any keys. Email is a separate setting.
    pub fn set_user_credentials(
        &mut self,
        registry: &str,
        credentials: &RegistryCredentials,
    ) -> io::Result<()> {
        let prefix = scope(registry)?;
        let literal = |s: &str| {
            !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control) && !s.contains("${")
        };
        let mut fields = Vec::new();
        match (&credentials.certfile, &credentials.keyfile) {
            (Some(cert), Some(key)) if literal(cert) && literal(key) => {
                fields.push(("certfile", cert.clone()));
                fields.push(("keyfile", key.clone()));
            }
            (None, None) => {}
            _ => return Err(invalid()),
        }
        match (
            &credentials.token,
            &credentials.username,
            &credentials.password,
        ) {
            (Some(token), _, _) if literal(token) => fields.push(("_authToken", token.clone())),
            (None, Some(name), Some(pass))
                if literal(name) && !name.contains(':') && !pass.is_empty() =>
            {
                fields.push(("username", name.clone()));
                fields.push(("_password", STANDARD.encode(pass)));
            }
            (None, Some(_), None) => return Err(io::Error::other("must include password")),
            (None, None, Some(_)) => return Err(io::Error::other("must include username")),
            (None, None, None) if !fields.is_empty() => {}
            _ => return Err(invalid()),
        }
        self.clear_user_credentials(registry)?;
        let user = self.layers.entry(Source::User).or_default();
        for (name, value) in fields {
            user.insert(format!("{prefix}:{name}"), vec![value]);
        }
        self.session = std::sync::Arc::new(());
        Ok(())
    }
}
