//! Conservative subset of npm's parse-conflict-json. With the version
//! absent from the common document and set on both sides, applying the
//! local changes over the incoming side yields exactly the local document.
//! Never merge the fields of two package records or infer missing metadata.
use crate::{Arborist, Shrinkwrap};
use serde_json::Value;

fn version(line: &str) -> Option<&str> {
    let field = line.trim().trim_end_matches(',');
    let value = field.strip_prefix("\"version\"")?.trim_start();
    let value = value.strip_prefix(':')?.trim().strip_prefix('"')?;
    value
        .strip_suffix('"')
        .filter(|v| modpkg_node_semver::valid(v).is_some())
}

pub(super) fn version_conflicts(arb: &Arborist, bytes: &[u8]) -> Option<Shrinkwrap> {
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()?;
    if !text.contains("<<<<<<< ") {
        return None;
    }
    let mut common = String::new();
    let mut local = String::new();
    let mut incoming = String::new();
    let mut lines = text.lines().peekable();
    let mut malformed = false;
    let mut conflicts = 0;
    while let Some(line) = lines.next() {
        if line.starts_with("<<<<<<< ") {
            let ours = lines.next()?;
            version(ours)?;
            if lines.next()? != "=======" {
                return None;
            }
            let theirs = lines.next()?;
            version(theirs)?;
            if !lines.next()?.starts_with(">>>>>>> ") {
                return None;
            }
            // The upstream v2 fixture has a dangling comma in each
            // alternative of the legacy table. The documents below are
            // used for matching only. Never install their package data.
            if lines
                .peek()
                .is_some_and(|s| s.trim_start().starts_with('}'))
                && ours.trim_end().ends_with(',')
                && theirs.trim_end().ends_with(',')
            {
                malformed = true;
                local.push_str(ours.trim_end().strip_suffix(',')?);
                incoming.push_str(theirs.trim_end().strip_suffix(',')?);
            } else {
                local.push_str(ours);
                incoming.push_str(theirs);
            }
            local.push('\n');
            incoming.push('\n');
            conflicts += 1;
        } else {
            for output in [&mut common, &mut local, &mut incoming] {
                output.push_str(line);
                output.push('\n');
            }
        }
    }
    let base: Value = serde_json::from_str(&common).ok()?;
    let ours: Value = serde_json::from_str(&local).ok()?;
    let theirs: Value = serde_json::from_str(&incoming).ok()?;
    if !matches!(ours["lockfileVersion"].as_u64(), Some(2 | 3)) {
        return None;
    }
    let mut matched = 0;
    for section in ["packages", "dependencies"] {
        if let Some(records) = ours[section].as_object() {
            for (key, record) in records {
                if !key.is_empty()
                    && record["version"] != theirs[section][key]["version"]
                    && base[section][key].get("version").is_none()
                {
                    matched += 1;
                }
            }
        }
    }
    if matched == 0 || matched != conflicts {
        return None;
    }
    Shrinkwrap::from_json(theirs)
        .ok()?
        .validate_install_format()
        .ok()?;
    let local = Shrinkwrap::from_json(ours).ok()?;
    if !malformed {
        return Some(local);
    }
    // When parse-conflict-json rejects the alternatives npm builds
    // from disk. Require the complete local inventory to agree before
    // using the same restricted base as a lockless install.
    local.validate_install_format().ok()?;
    let actual = arb.unlocked_install_base().ok()??;
    let lock = Shrinkwrap::from_json(actual.lockfile().ok()?).ok()?;
    if lock.packages.len() != local.packages.len() {
        return None;
    }
    for (location, package) in &local.packages {
        if !location.is_empty() && package["version"] != lock.packages.get(location)?["version"] {
            return None;
        }
    }
    Some(lock)
}
