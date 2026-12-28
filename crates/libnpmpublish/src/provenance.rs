//! Structural validation of explicitly supplied npm provenance bundles.
//! These checks cannot establish authenticity. Publishing still requires a trusted verifier.
#[cfg(any(test, feature = "sigstore-tuf"))]
mod signing;
mod statement;
#[cfg(feature = "sigstore-tuf")]
mod verified;
use super::*;
#[cfg(feature = "sigstore-tuf")]
pub use signing::Signing;
pub use statement::{Build, statement};
use std::{fmt::Write, io::Read};
#[cfg(feature = "sigstore-tuf")]
pub use verified::Supplied;

/// Resolve the source before OIDC inference. Only a caller with an explicit
/// verification policy may opt into a manifest-specified file. Keep the
/// original spelling so subsequent hooks cannot substitute another path.
pub fn selected_file<'a>(
    project: &Path,
    explicit: Option<&'a Path>,
    manifest: &'a Value,
) -> Result<Option<&'a Path>, String> {
    if let Some(path) = explicit {
        return Ok(Some(path));
    }
    let Some(value) = manifest["publishConfig"].get("provenance-file") else {
        return Ok(None);
    };
    let invalid = "EUSAGE: expected a provenance file inside the package";
    let path = Path::new(value.as_str().ok_or(invalid)?);
    let root = project.canonicalize().map_err(|_| invalid)?;
    let full = project.join(path);
    let relative = full
        .strip_prefix(project)
        .or_else(|_| full.strip_prefix(&root))
        .map_err(|_| invalid)?;
    if relative.file_name().is_none()
        || relative
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(invalid.into());
    }
    let parent = full.parent().ok_or(invalid)?;
    if !parent
        .canonicalize()
        .is_ok_and(|dir| dir.starts_with(&root))
        || full.is_symlink()
    {
        return Err(invalid.into());
    }
    Ok(Some(path))
}

pub(super) fn read_bundle(path: &Path) -> Result<(Value, Value), String> {
    const INVALID: &str = "Invalid provenance provided";
    const LIMIT: u64 = 8 * 1024 * 1024;
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err(INVALID.into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| INVALID)?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    let bundle: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let payload = bundle["dsseEnvelope"]["payload"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("No dsseEnvelope with payload found")?;
    let mut statement: Value = STANDARD
        .decode(payload)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .ok_or("Failed to parse payload")?;
    let subjects = statement
        .get_mut("subject")
        .and_then(Value::as_array_mut)
        .filter(|a| !a.is_empty())
        .ok_or("No subject found in sigstore bundle payload")?;
    if subjects.len() > 1 {
        return Err("Found more than one subject in the sigstore bundle payload".into());
    }
    Ok((bundle, subjects.remove(0)))
}

fn package_purl(contents: &Value) -> Result<String, String> {
    let name = contents["name"].as_str().ok_or("Missing package name")?;
    let version = contents["version"]
        .as_str()
        .ok_or("Missing package version")?;
    let purl = resolve(Some(name), version, Path::new("."))
        .and_then(|spec| modpkg_npm_package_arg::to_purl(&spec, None))
        .map_err(|_| "Invalid package identity")?;
    Ok(purl)
}

fn package_digest(contents: &Value) -> Result<String, String> {
    let digest = contents["integrity"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha512-"))
        .and_then(|s| STANDARD.decode(s).ok())
        .filter(|d| d.len() == 64)
        .ok_or("Missing package SHA-512 integrity")?;
    let mut hex = String::with_capacity(128);
    for byte in digest {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    Ok(hex)
}

pub(super) fn check_subject(subject: &Value, contents: &Value) -> Result<(), String> {
    if subject["name"] != package_purl(contents)? {
        return Err("Provenance subject does not match the package".into());
    }
    if subject["digest"]["sha512"] != package_digest(contents)? {
        return Err("Provenance subject digest does not match the package".into());
    }
    Ok(())
}

/// Build an offline preview from a local archive. The caller supplies the
/// trusted verifier. This does not sign, upload, or enable publishing.
pub fn preview(
    base: &Url,
    path: &Path,
    opts: &Options,
    verify: impl FnOnce(&Value) -> Result<(), String>,
) -> Result<Value, String> {
    validate_remote_url(base.as_str()).map_err(|_| "Invalid registry URL")?;
    if opts.provenance {
        return Err("EUSAGE: provenance and provenance-file cannot be used together".into());
    }
    let file = opts
        .provenance_file
        .as_deref()
        .ok_or("Missing provenance file")?;
    let (bundle, subject) = read_bundle(file)?;
    let archive = read_tarball(path)?;
    let (tag, access) = settings(path, &archive.manifest, opts)?;
    check_subject(&subject, &archive.contents)?;
    verify(&bundle)?;
    let doc = metadata_document(base, &archive, opts, &tag, &access)?;
    attach(doc, &bundle, &tag)
}

pub(super) fn attach(mut doc: Value, bundle: &Value, tag: &str) -> Result<Value, String> {
    let media_type = bundle["mediaType"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Missing provenance media type")?;
    let name = doc["name"].as_str().ok_or("Missing package name")?;
    let version = doc["dist-tags"][tag].as_str().ok_or("Missing version")?;
    let key = format!("{name}-{version}.sigstore");
    let data = bundle.to_string();
    // JS string.length counts UTF-16 code units.
    doc["_attachments"][key] = json!({
        "content_type":media_type,"data":data,"length":data.encode_utf16().count()
    });
    Ok(doc)
}

fn provider(present: impl Fn(&str) -> bool) -> Result<(), String> {
    if present("GITHUB_ACTIONS") {
        if !present("ACTIONS_ID_TOKEN_REQUEST_URL") {
            return Err(r#"EUSAGE: Provenance generation in GitHub Actions requires "write" access to the "id-token" permission"#.into());
        }
    } else if present("GITLAB_CI") {
        if !present("SIGSTORE_ID_TOKEN") {
            return Err(concat!(
                "EUSAGE: Provenance generation in GitLab CI requires \"SIGSTORE_ID_TOKEN\" ",
                "with \"sigstore\" audience to be present in \"id_tokens\". For more info see:\n",
                "https://docs.gitlab.com/ee/ci/secrets/id_token_authentication.html"
            )
            .into());
        }
    } else {
        return Err(
            "EUSAGE: Automatic provenance generation not supported for this provider".into(),
        );
    }
    Ok(())
}

/// Check automatic provenance prerequisites. Visibility is supplied by the
/// caller so a dry run never needs to perform an authenticated request.
pub fn preflight(
    present: impl Fn(&str) -> bool,
    access: Option<&str>,
    visibility: impl FnOnce() -> Result<Value, String>,
) -> Result<(), String> {
    provider(present)?;
    if access != Some("public") {
        let public = match visibility() {
            Ok(doc) => doc["public"] == true,
            Err(code) if code == "E404" => false,
            Err(error) => return Err(error),
        };
        if !public {
            return Err("EUSAGE: Can't generate provenance for new or private package, you must set `access` to public.".into());
        }
    }
    Ok(())
}

pub(super) fn automatic_error(present: impl Fn(&str) -> bool) -> String {
    match provider(present) {
        Ok(()) => "ENOTSUP: automatic provenance signing is unavailable".into(),
        Err(error) => error,
    }
}

#[test]
fn unsupported_environment() {
    let error = automatic_error(|_| false);
    assert!(error.starts_with("EUSAGE") && error.contains("not supported"));
}

#[test]
fn insufficient_permissions() {
    let error = automatic_error(|key| key == "GITHUB_ACTIONS");
    assert!(error.starts_with("EUSAGE") && error.contains(r#"requires "write" access"#));
}
