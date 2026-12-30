//! Git attributes and URL handling from lib/npa.js.
use super::{Error, Kind, PackageSpec, error};
use percent_encoding::percent_decode_str;
use url::{Position, Url};

fn decode_git_range(value: &str) -> Result<String, Error> {
    // decodeURIComponent rejects incomplete escapes that percent_decode_str
    // would otherwise preserve as literal text.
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

fn set_git_attrs(
    res: &mut PackageSpec,
    fragment: &str,
    warn: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    if fragment.is_empty() {
        return Ok(());
    }
    for part in fragment.split("::") {
        // npm-package-arg e63b9418 setGitAttrs destructures just the first
        // two fields. Only semver is URI-decoded, after the split.
        let mut fields = part.split(':');
        let has_ref = matches!(res.git_committish.as_deref(), Some(s) if !s.is_empty());
        match (fields.next(), fields.next()) {
            (Some("semver"), Some(value)) => {
                if has_ref {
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
            (Some("path"), Some(value)) => {
                if res.git_subdir.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing path with a second path",
                    ));
                }
                res.git_subdir = Some(format!("/{value}"));
            }
            (name, Some(_)) => {
                let name = name.unwrap_or_default();
                warn(&format!(r#"ignoring unknown key "{name}""#));
            }
            (_, None) => {
                if res.git_range.is_some() {
                    return Err(error(
                        "EINVALIDGIT",
                        "cannot override existing semver range with a committish",
                    ));
                }
                if has_ref {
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

pub(super) fn from_hosted_git(
    res: &mut PackageSpec,
    spec: &str,
    warn: &mut dyn FnMut(&str),
) -> Result<bool, Error> {
    let Some(host) = modpkg_hosted_git_info::from_url(spec) else {
        return Ok(false);
    };
    res.hosted = Some(host.provider);
    res.kind = Kind::Git;
    res.save_spec = Some(host.to_string());
    res.fetch_spec = host.fetch_spec();
    set_git_attrs(res, host.committish.as_deref().unwrap_or_default(), warn)?;
    Ok(true)
}

fn scp_address(address: &str, fragment: &str) -> bool {
    let Some((prefix, suffix)) = address.split_once(':') else {
        return false;
    };
    if prefix.is_empty() || suffix.is_empty() {
        return false;
    }
    if fragment.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
        return false;
    }
    // npm's isPortNumber checks the entire capture, including the path.
    !address.split('/').any(|segment| {
        segment
            .rsplit_once(':')
            .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()))
    })
}

pub(super) fn from_url(
    res: &mut PackageSpec,
    spec: &str,
    scheme: &str,
    warn: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    res.save_spec = Some(spec.into());
    let (base, fragment) = spec.split_once('#').unwrap_or((spec, ""));
    if let Some(address) = base.strip_prefix("git+ssh://")
        && scp_address(address, fragment)
    {
        res.kind = Kind::Git;
        res.fetch_spec = Some(address.into());
        return set_git_attrs(res, fragment, warn);
    }
    let normalized;
    let spec = if spec.starts_with("git+file://") {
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
            set_git_attrs(res, parsed.fragment().unwrap_or_default(), warn)?;
            parsed.set_fragment(None);
            let fetch = parsed
                .as_str()
                .strip_prefix("git+")
                .unwrap_or(parsed.as_str());
            // npm restores the colon only for /^git\+file:\/\/[a-z]:/i.
            // URL.host includes an explicit port, unlike URL.hostname.
            let drive = scheme == "git+file"
                && matches!(
                    spec.as_bytes().get("git+file:".len()..),
                    Some([b'/', b'/', letter, b':', ..]) if letter.is_ascii_alphabetic()
                );
            res.fetch_spec = Some(if drive {
                let host = &parsed[Position::BeforeHost..Position::AfterPort];
                format!("file://{}:{}", host.to_ascii_lowercase(), parsed.path())
            } else {
                fetch.into()
            });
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

    // npm/npm-package-arg e63b9418 test/basic.js:262,274 and lib/npa.js
    // setGitAttrs. Unknown keys warn in order without consuming the next ref.
    #[test]
    fn unknown_git_attributes_warn_without_discarding_known_fields() {
        let base = Path::new(".");
        let mut warnings = Vec::new();
        let mut warn = |msg: &str| warnings.push(msg.to_owned());
        let url = "git+https://example.test/a.git#mode:x::semver:1::other:y";
        let spec = crate::resolve_with_warnings(Some("a"), url, base, &mut warn).unwrap();
        assert_eq!(spec.git_range.as_deref(), Some("1"));
        let hosted = "github:user/repo#mode:x::path:dist";
        let spec = crate::npa_with_warnings(hosted, base, &mut warn).unwrap();
        assert_eq!(spec.git_subdir.as_deref(), Some("/dist"));
        let scp = "git+ssh://user@example.test:repo.git#mode:x::branch";
        let spec = crate::npa_with_warnings(scp, base, &mut warn).unwrap();
        assert_eq!(spec.git_committish.as_deref(), Some("branch"));
        let mode = r#"ignoring unknown key "mode""#;
        let other = r#"ignoring unknown key "other""#;
        assert_eq!(warnings, [mode, other, mode, mode]);
    }

    // Extend npm/npm-package-arg e63b9418 test/basic.js:202-222 with
    // the boundaries of fromURL's SCP capture and isPortNumber regex.
    #[test]
    fn ssh_port_detection_checks_every_segment_before_the_fragment() {
        let base = Path::new(".");
        for (address, fetch) in [
            ("mydomain.com:foo/bar", "mydomain.com:foo/bar"),
            ("mydomain.com:1234", "ssh://mydomain.com:1234"),
            ("mydomain.com:1234/hey", "ssh://mydomain.com:1234/hey"),
            ("code.example:123repo/path", "code.example:123repo/path"),
            ("code.example/repo:123", "ssh://code.example/repo:123"),
            ("code.example/repo:123/x", "ssh://code.example/repo:123/x"),
            ("code.example:", "ssh://code.example"),
        ] {
            let spec = format!("git+ssh://{address}#1.2.3");
            let parsed = npa(&spec, base).unwrap();
            assert_eq!(parsed.kind, Kind::Git);
            assert_eq!(parsed.fetch_spec.as_deref(), Some(fetch));
            assert_eq!(parsed.save_spec.as_deref(), Some(spec.as_str()));
            assert_eq!(parsed.git_committish.as_deref(), Some("1.2.3"));
        }
        for spec in [
            "git+ssh://:repo",
            "git+ssh://code.example:owner/repo:123/path",
            "git+ssh://code.example:owner/repo#line\nbreak",
        ] {
            assert_eq!(npa(spec, base).unwrap_err().code, "ERR_INVALID_URL");
        }
    }

    // Extend npm/npm-package-arg e63b9418 test/basic.js:354-362 with
    // the drive-letter and backslash handling in fromURL.
    #[test]
    fn git_file_drive_handling_preserves_other_url_forms() {
        for (url, fetch) in [
            ("git+file://path/to/repo", "file://path/to/repo"),
            (r"git+file://C:\dir\repo", "file://c:/dir/repo"),
            (r"git+file:///C:\dir\repo", "file:///C:/dir/repo"),
            (r"GIT+FILE:///C:\dir\repo", r"file:///C:\dir\repo"),
            (r"git+file:C:\dir\repo", r"file:C:\dir\repo"),
            ("git+file://1:/dir/repo", "file://1/dir/repo"),
            ("git+file://1:1234/path", "file://1:1234/path"),
            ("git+file://A:1234/dir", "file://a:1234:/dir"),
            ("git+file:/ab:c", "file:/ab:c"),
        ] {
            let spec = format!("{url}#1.2.3");
            let parsed = npa(&spec, Path::new(".")).unwrap();
            assert_eq!(parsed.kind, Kind::Git);
            assert_eq!(parsed.name, None);
            assert_eq!(parsed.escaped_name, None);
            assert_eq!(parsed.raw, spec);
            assert_eq!(parsed.save_spec.as_deref(), Some(spec.as_str()));
            assert_eq!(parsed.fetch_spec.as_deref(), Some(fetch), "{url}");
            assert_eq!(parsed.git_committish.as_deref(), Some("1.2.3"));
        }
    }

    #[test]
    fn mixed_case_git_schemes_preserve_the_requested_spelling() {
        // npm/npm-package-arg e63b9418 lib/npa.js isURL and fromURL.
        let base = Path::new(".");
        for (spec, fetch) in [
            (
                "GIT+HTTPS://code.example/repo.git#main",
                "https://code.example/repo.git",
            ),
            (
                "gIt+SSH://code.example:2222/x/y.git#main",
                "ssh://code.example:2222/x/y.git",
            ),
        ] {
            let parsed = npa(spec, base).unwrap();
            assert_eq!(parsed.kind, Kind::Git);
            assert_eq!(parsed.name, None);
            assert_eq!(parsed.save_spec.as_deref(), Some(spec));
            assert_eq!(parsed.fetch_spec.as_deref(), Some(fetch));
            assert_eq!(parsed.git_committish.as_deref(), Some("main"));
        }
        let spec = "GiT+https://code.example/repo.git#semver:%5E2";
        let parsed = npa(&format!("foo@{spec}"), base).unwrap();
        assert_eq!(parsed.kind, Kind::Git);
        assert_eq!(parsed.name.as_deref(), Some("foo"));
        assert_eq!(parsed.raw_spec, spec);
        assert_eq!(parsed.save_spec.as_deref(), Some(spec));
        assert_eq!(parsed.git_range.as_deref(), Some("^2"));

        let err = npa("GIT+BOGUS://code.example/repo", base).unwrap_err();
        assert_eq!(err.code, "EUNSUPPORTEDPROTOCOL");
    }

    #[test]
    fn git_attributes_take_two_fields_and_ignore_an_empty_prior_ref() {
        let base = Path::new(".");
        let url = "git+https://code.example/repo.git";
        let parse = |fragment: &str| npa(&format!("{url}#{fragment}"), base);
        for (fragment, expected) in [
            ("main::path:src:sub", "/src"),
            ("main::path:src%3Asub", "/src%3Asub"),
            ("::main::path:packages/widget:ignored", "/packages/widget"),
        ] {
            let parsed = parse(fragment).unwrap();
            assert_eq!(parsed.git_committish.as_deref(), Some("main"));
            assert_eq!(parsed.git_subdir.as_deref(), Some(expected));
        }
        let parsed = parse("::semver:%5E2::path:foo:bar").unwrap();
        assert_eq!(parsed.git_range.as_deref(), Some("^2"));
        assert_eq!(parsed.git_subdir.as_deref(), Some("/foo"));
        for fragment in ["main::next", "main::semver:2", "path:foo:bar::path:other"] {
            assert_eq!(parse(fragment).unwrap_err().code, "EINVALIDGIT");
        }
    }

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
