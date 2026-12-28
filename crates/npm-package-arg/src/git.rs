//! Git attributes and URL handling from lib/npa.js.
use super::{Error, Kind, PackageSpec, error};
use percent_encoding::percent_decode_str;
use url::Url;

fn decode_git_range(value: &str) -> Result<String, Error> {
    // setGitAttrs takes the second colon-delimited field before decoding.
    // decodeURIComponent rejects incomplete escapes that percent_decode_str
    // would otherwise preserve as literal text.
    let value = value.split_once(':').map_or(value, |(range, _)| range);
    let malformed = || error("EINVALIDGIT", "URI malformed");
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            for _ in 0..2 {
                if !bytes.next().is_some_and(|b| b.is_ascii_hexdigit()) {
                    return Err(malformed());
                }
            }
        }
    }
    percent_decode_str(value)
        .decode_utf8()
        .map(|range| range.into_owned())
        .map_err(|_| malformed())
}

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
                res.git_range = Some(decode_git_range(value)?);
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

pub(super) fn from_hosted_git(res: &mut PackageSpec, spec: &str) -> Result<bool, Error> {
    let Some(host) = modpkg_hosted_git_info::from_url(spec) else {
        return Ok(false);
    };
    res.hosted = Some(host.provider);
    res.kind = Kind::Git;
    res.save_spec = Some(host.to_string());
    res.fetch_spec = host.fetch_spec();
    set_git_attrs(res, host.committish.as_deref().unwrap_or_default())?;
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

// Extend npm/npm-package-arg e63b9418 test/basic.js:262,274 and the
// setGitAttrs implementation with URI decoding boundaries for Git ranges.
#[cfg(test)]
mod tests {
    use crate::{Kind, npa};
    use std::path::Path;

    #[test]
    fn git_range_decodes_once_after_splitting_attributes() {
        for base in [
            "git+ssh://git@notgithub.com/user/foo",
            "git+ssh://git@notgithub.com:user/foo",
        ] {
            for (encoded, expected) in [
                ("%5E1.2.3", "^1.2.3"),
                ("%3E%3D1%20%3C2", ">=1 <2"),
                ("%25", "%"),
                ("%2520", "%20"),
                ("v1:later", "v1"),
                ("%3A2", ":2"),
                ("%C3%A9", "é"),
            ] {
                let arg = format!("{base}#semver:{encoded}::path:src");
                let parsed = npa(&arg, Path::new(".")).unwrap();
                assert_eq!(parsed.kind, Kind::Git);
                assert_eq!(parsed.git_range.as_deref(), Some(expected), "{arg}");
                assert_eq!(parsed.git_subdir.as_deref(), Some("/src"));
                assert_eq!(parsed.save_spec.as_deref(), Some(arg.as_str()));
            }
            for invalid in ["%", "%2", "%GG", "%2Z", "%FF", "%C3%28", "%25%"] {
                let arg = format!("{base}#semver:{invalid}");
                let err = npa(&arg, Path::new(".")).unwrap_err();
                assert_eq!(err.code, "EINVALIDGIT");
                assert_eq!(err.message, "URI malformed");
            }
        }
    }
}
