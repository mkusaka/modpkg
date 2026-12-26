//! Git attributes and URL handling from lib/npa.js.
use super::{Error, Kind, PackageSpec, error};
use percent_encoding::percent_decode_str;
use url::Url;

fn set_git_attrs(res: &mut PackageSpec, fragment: &str) -> Result<(), Error> {
    if fragment.is_empty() {
        return Ok(());
    }
    for part in fragment.split("::") {
        match part.split_once(':') {
            Some(("semver", value)) => {
                if res.git_committish.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing committish with a semver range",
                    ));
                }
                if res.git_range.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing semver range with a second semver range",
                    ));
                }
                res.git_range = Some(
                    percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| error("EINVALIDGIT", "URI malformed"))?
                        .into_owned(),
                );
            }
            Some(("path", value)) => {
                if res.git_subdir.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing path with a second path",
                    ));
                }
                res.git_subdir = Some(format!("/{value}"));
            }
            Some(_) => (),
            None => {
                if res.git_range.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing semver range with a committish",
                    ));
                }
                if res.git_committish.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing committish with a second committish",
                    ));
                }
                res.git_committish = Some(part.to_owned());
            }
        }
    }
    Ok(())
}

fn host(hostname: &str) -> Option<&'static str> {
    match hostname {
        "github.com" => Some("github"),
        "gitlab.com" => Some("gitlab"),
        "bitbucket.org" => Some("bitbucket"),
        _ => None,
    }
}

fn shortcut(path: &str) -> bool {
    path.split_once('/').is_some_and(|(user, repo)| {
        !user.is_empty()
            && !repo.is_empty()
            && !user.starts_with(['.', '-', '@'])
            && !user.contains([':', ' '])
            && !repo.contains(['/', ' ', '@', ':'])
    })
}

pub(super) fn from_hosted_git(res: &mut PackageSpec, spec: &str) -> Result<bool, Error> {
    let (base, fragment) = spec.split_once('#').unwrap_or((spec, ""));
    let suffix = &spec[base.len()..];
    let (provider, save, fetch) = if let Some((proto, address)) = base.split_once("://") {
        if !matches!(
            proto,
            "git+https" | "https" | "git+ssh" | "ssh" | "git" | "http" | "git+http"
        ) {
            return Ok(false);
        }
        let addr = address.strip_prefix("git@").unwrap_or(address);
        let Some((domain, path)) = addr.split_once(['/', ':']) else {
            return Ok(false);
        };
        let Some(provider) = host(domain) else {
            return Ok(false);
        };
        if !shortcut(path) || is_port(address) || path.ends_with(".tgz") {
            return Ok(false);
        }
        let proto = proto.strip_prefix("git+").unwrap_or(proto);
        let user = if proto == "ssh" { "git@" } else { "" };
        let repo = path.strip_suffix(".git").unwrap_or(path);
        let fetch = format!("{proto}://{user}{domain}/{repo}.git");
        let prefix = if proto == "git" { "" } else { "git+" };
        (provider, format!("{prefix}{fetch}{suffix}"), Some(fetch))
    } else {
        let (provider, path) = match base.split_once(':') {
            Some(("github", s)) => ("github", s),
            Some(("gitlab", s)) => ("gitlab", s),
            Some(("bitbucket", s)) => ("bitbucket", s),
            None => ("github", base),
            _ => return Ok(false),
        };
        if !shortcut(path) {
            return Ok(false);
        }
        (
            provider,
            format!(
                "{provider}:{}{suffix}",
                path.strip_suffix(".git").unwrap_or(path)
            ),
            None,
        )
    };
    res.hosted = Some(provider);
    res.kind = Kind::Git;
    res.save_spec = Some(save);
    res.fetch_spec = fetch;
    set_git_attrs(res, fragment)?;
    Ok(true)
}

fn is_port(address: &str) -> bool {
    let authority = address.split('/').next().unwrap_or_default();
    authority
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()))
}

pub(super) fn from_url(res: &mut PackageSpec, spec: &str, scheme: &str) -> Result<(), Error> {
    res.save_spec = Some(spec.into());
    let (base, fragment) = spec.split_once('#').unwrap_or((spec, ""));
    if let Some(address) = base.strip_prefix("git+ssh://")
        && address.contains(':')
        && !is_port(address)
    {
        res.kind = Kind::Git;
        res.fetch_spec = Some(address.into());
        return set_git_attrs(res, fragment);
    }
    let normalized;
    let spec = if scheme == "git+file" {
        normalized = spec.replace('\\', "/");
        &normalized
    } else {
        spec
    };
    let mut parsed = Url::parse(spec).map_err(|_| error("ERR_INVALID_URL", "Invalid URL"))?;
    match scheme {
        "http" | "https" => {
            res.kind = Kind::Remote;
            res.fetch_spec = res.save_spec.clone();
        }
        "git" | "git+http" | "git+https" | "git+rsync" | "git+ftp" | "git+file" | "git+ssh" => {
            res.kind = Kind::Git;
            set_git_attrs(res, parsed.fragment().unwrap_or_default())?;
            parsed.set_fragment(None);
            let fetch = parsed
                .as_str()
                .strip_prefix("git+")
                .unwrap_or(parsed.as_str());
            res.fetch_spec = Some(
                if scheme == "git+file" && spec.as_bytes().get(12) == Some(&b':') {
                    format!(
                        "file://{}:{}",
                        parsed.host_str().unwrap_or_default().to_ascii_lowercase(),
                        parsed.path()
                    )
                } else {
                    fetch.into()
                },
            );
        }
        _ => {
            return Err(error(
                "EUNSUPPORTEDPROTOCOL",
                format!("Unsupported URL Type \"{scheme}:\": {spec}"),
            ));
        }
    }
    Ok(())
}
