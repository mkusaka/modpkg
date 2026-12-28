//! User-scoped client certificates for identity and explicit publish requests.
//! The TLS identity belongs to one request, never an origin-wide pool.
use modpkg_config::{Config, Source};
use std::{
    fs,
    io::{self, Error, ErrorKind, Read},
    path::Path,
};
use ureq::tls::{ClientCert, PemItem, PrivateKey, parse_pem};
use url::{Position, Url};

pub(super) struct Pair<'a> {
    pub(super) cert: &'a Path,
    pub(super) key: &'a Path,
}

pub(super) fn scoped<'a>(url: &Url, cfg: &'a Config) -> Option<Pair<'a>> {
    if url.scheme() != "https" {
        return None;
    }
    if url.path().ends_with("/-/whoami")
        && let Some(registry) = cfg.get("registry")
        && super::endpoint(registry, "-/whoami").ok().as_ref() == Some(url)
    {
        return pair(cfg, registry);
    }
    None
}

pub(super) fn scoped_get<'a>(url: &Url, cfg: &'a Config) -> Option<Pair<'a>> {
    if url.scheme() != "https" || url.path().ends_with("/-/whoami") {
        return scoped(url, cfg);
    }
    // Only a scope and mapping selected by the caller or user can opt in
    // to mutual TLS. A package name or project npmrc alone cannot do so.
    let trusted = |key: &str| {
        matches!(cfg.source(key), Some(Source::User | Source::Cli)) && !cfg.interpolated(key)
    };
    let scope = cfg.get("scope")?.trim_start_matches('@');
    if scope.is_empty() || !trusted("scope") {
        return None;
    }
    let key = format!("@{scope}:registry");
    let registry = cfg.get(&key)?;
    if !trusted(&key) || !super::in_registry(registry, url.as_str()) {
        return None;
    }
    pair(cfg, registry)
}

// Publication is an explicit operation. Never select a client certificate
// through a package name, archive URL, redirect or implicit registry.
pub(super) fn publication<'a>(url: &Url, cfg: &'a Config, stage: bool) -> Option<Pair<'a>> {
    if cfg.source("registry") != Some(Source::Cli)
        || cfg.interpolated("registry")
        || url.scheme() != "https"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let registry = cfg.get("registry")?;
    let prefix = if stage { "-/stage/package/" } else { "" };
    let base = super::endpoint(registry, prefix).ok()?;
    let package = url.as_str().strip_prefix(base.as_str())?;
    if package.is_empty() || package.contains('/') || package.starts_with('-') {
        return None;
    }
    pair(cfg, registry)
}

fn pair<'a>(cfg: &'a Config, registry: &str) -> Option<Pair<'a>> {
    let base = super::endpoint(registry, "").ok()?;
    let scope = &base[Position::BeforeHost..Position::AfterPath];
    let path = |field: &str| {
        let name = format!("//{scope}:{field}");
        if cfg.source(&name) != Some(Source::User) {
            return None;
        }
        let path = Path::new(cfg.get(&name)?);
        path.is_absolute().then_some(path)
    };
    Some(Pair {
        cert: path("certfile")?,
        key: path("keyfile")?,
    })
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    const LIMIT: u64 = 1024 * 1024;
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    if meta.is_dir() {
        return Err(Error::new(ErrorKind::IsADirectory, "EISDIR"));
    }
    if !meta.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "invalid TLS file"));
    }
    let mut bytes = Vec::new();
    let file = fs::File::open(path)?;
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::new(ErrorKind::InvalidData, "TLS file too large"));
    }
    Ok(Some(bytes))
}

impl Pair<'_> {
    pub(super) fn client(&self) -> io::Result<Option<ClientCert>> {
        let (Some(cert), Some(key)) = (read(self.cert)?, read(self.key)?) else {
            return Ok(None);
        };
        let invalid = || Error::new(ErrorKind::InvalidData, "invalid TLS identity");
        let mut chain = Vec::new();
        for item in parse_pem(&cert) {
            if let PemItem::Certificate(cert) = item.map_err(|_| invalid())? {
                chain.push(cert);
            }
        }
        if chain.is_empty() {
            return Err(invalid());
        }
        let key = PrivateKey::from_pem(&key).map_err(|_| invalid())?;
        Ok(Some(ClientCert::new_with_certs(&chain, key)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_trusted_scope_mappings_can_select_a_get_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user.npmrc");
        let project = tmp.path().join(".npmrc");
        let base = "https://registry.example/team/";
        let scope = "//registry.example/team/";
        let dir = tmp.path().to_string_lossy().replace('\\', "/");
        let pair = format!("{scope}:certfile={dir}/cert\n{scope}:keyfile={dir}/key\n");
        let mapping = format!("scope=@test\n@test:registry={base}\n");
        let load = |settings: &str, local: &str| {
            fs::write(&user, settings).unwrap();
            fs::write(&project, local).unwrap();
            let cli = [("userconfig".into(), user.display().to_string())];
            Config::load_from(tmp.path(), &Default::default(), &cli.into(), None).unwrap()
        };
        let url = crate::endpoint(base, "hello").unwrap();
        let cfg = load(&format!("{pair}{mapping}"), "");
        assert!(scoped_get(&url, &cfg).is_some());
        assert!(scoped(&url, &cfg).is_none());
        for other in [
            "https://registry.example/teammate/hello",
            "https://elsewhere.example/team/hello",
            "http://registry.example/team/hello",
            "https://registry.example/team/hello?name=pkg",
        ] {
            assert!(scoped_get(&Url::parse(other).unwrap(), &cfg).is_none());
        }
        assert!(scoped_get(&url, &load(&pair, &mapping)).is_none());
        assert!(scoped_get(&url, &load(&mapping, &pair)).is_none());
    }

    // npm-registry-fetch/test/auth.js:465
    #[test]
    fn certfile_and_keyfile_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let cert = tmp.path().join("my.cert");
        fs::write(&cert, "my cert").unwrap();
        let key = tmp.path().join("nosuch.key");
        let user = tmp.path().join("user.npmrc");
        let scope = "//my.custom.registry/here/";
        let registry = format!("https:{scope}");
        let url = crate::endpoint(&registry, "-/whoami").unwrap();
        let load = |key: &Path| {
            let cert = cert.to_string_lossy().replace('\\', "/");
            let key = key.to_string_lossy().replace('\\', "/");
            let rc = format!("{scope}:certfile={cert}\n{scope}:keyfile={key}\n");
            fs::write(&user, rc).unwrap();
            let cli = [
                ("registry".into(), registry.clone()),
                ("userconfig".into(), user.display().to_string()),
            ];
            Config::load_from(tmp.path(), &Default::default(), &cli.into(), None).unwrap()
        };
        let cfg = load(&key);
        let pair = scoped(&url, &cfg).unwrap();
        assert_eq!(pair.cert, cert);
        assert_eq!(pair.key, key);
        assert!(pair.client().unwrap().is_none());
        assert!(crate::get_auth(url.as_str(), &cfg).unwrap().is_none());
        let cfg = load(tmp.path());
        let err = scoped(&url, &cfg).unwrap().client().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::IsADirectory);
        assert_eq!(err.to_string(), "EISDIR");
    }
}
