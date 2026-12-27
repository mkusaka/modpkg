//! Structural validation of explicitly supplied npm provenance bundles.
//! These checks cannot establish authenticity. Publishing still requires a trusted verifier.
use super::*;
use std::{fmt::Write, io::Read};

pub(super) fn subject(path: &Path) -> Result<Value, String> {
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
    Ok(subjects.remove(0))
}

pub(super) fn check_subject(subject: &Value, contents: &Value) -> Result<(), String> {
    let name = contents["name"].as_str().ok_or("Missing package name")?;
    let version = contents["version"]
        .as_str()
        .ok_or("Missing package version")?;
    let purl = resolve(Some(name), version, Path::new("."))
        .and_then(|spec| modpkg_npm_package_arg::to_purl(&spec, None))
        .map_err(|_| "Invalid package identity")?;
    if subject["name"] != purl {
        return Err("Provenance subject does not match the package".into());
    }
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
    if subject["digest"]["sha512"] != hex {
        return Err("Provenance subject digest does not match the package".into());
    }
    Ok(())
}

pub(super) fn automatic_error(present: impl Fn(&str) -> bool) -> String {
    if present("GITHUB_ACTIONS") {
        if !present("ACTIONS_ID_TOKEN_REQUEST_URL") {
            return r#"EUSAGE: Provenance generation in GitHub Actions requires "write" access to the "id-token" permission"#.into();
        }
    } else if present("GITLAB_CI") {
        if !present("SIGSTORE_ID_TOKEN") {
            return "EUSAGE: Provenance generation in GitLab CI requires SIGSTORE_ID_TOKEN".into();
        }
    } else {
        return "EUSAGE: Automatic provenance generation not supported for this provider".into();
    }
    "ENOTSUP: automatic provenance signing is unavailable".into()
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
