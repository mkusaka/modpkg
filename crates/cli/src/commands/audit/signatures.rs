//! npm/cli lib/utils/verify-signatures.js, using the registry keys endpoint.
//! Sigstore TUF and attestations require independent trust metadata.
use super::{Arborist, Value, json};
use modpkg_arborist::EdgeType;
use modpkg_config::Config;
use modpkg_pacote::registry::attestations::{SigstoreVerifier, Verification};
use std::{
    collections::{BTreeMap, HashSet},
    io::IsTerminal,
    time::Instant,
};

const UNSUPPORTED: &str =
    "found no dependencies to audit that were installed from a supported registry";

mod key_source;
#[cfg(feature = "sigstore-tuf")]
mod tuf;
#[cfg(feature = "sigstore-tuf")]
mod verified;
use key_source::{TrustProvider, signing_keys};

#[cfg(feature = "sigstore-tuf")]
pub(super) fn trusted_root(offline: bool) -> Result<Vec<u8>, String> {
    tuf::Provider::new(offline)
        .target("trusted_root.json")?
        .ok_or_else(|| "ETUF: Sigstore trusted root target is missing".into())
}

// Public key endpoints can return a short explanation for a service
// failure. Never echo authenticated replies, URLs, identifiers or headers.
fn public_failure(body: &Value) -> Option<&str> {
    let detail = body["error"].as_str()?;
    let mut words = detail.split(' ');
    if detail.len() > 96
        || !detail.contains(' ')
        || !words.all(|word| {
            (1..=16).contains(&word.len())
                && word.bytes().all(|b| b.is_ascii_alphabetic())
                && !matches!(
                    word.to_ascii_lowercase().as_str(),
                    "bearer" | "basic" | "token" | "password" | "secret"
                )
        })
    {
        return None;
    }
    Some(detail)
}

fn registry_keys(cfg: &Config, registry: &str) -> Result<Vec<Value>, String> {
    let url = super::super::ping::endpoint(registry, "-/npm/v1/keys")?;
    if cfg.offline() {
        return Err("ENOTCACHED: Cannot retrieve registry signing keys in offline mode".into());
    }
    let body = match modpkg_npm_registry_fetch::get_with_config(url.as_str(), cfg) {
        Ok(data) => data,
        Err(e) if e.to_string().starts_with("E404:") || e.to_string().starts_with("E400:") => {
            return Ok(vec![]);
        }
        Err(e) => {
            if let Some(http) = e.get_ref().and_then(|error| {
                error.downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>()
            }) && http.status.is_server_error()
                && modpkg_npm_registry_fetch::public_metadata(url.as_str(), cfg).unwrap_or(false)
                && let Some(body) = http.json()
                && let Some(detail) = public_failure(&body)
            {
                return Err(format!("{}: {detail}", http.code));
            }
            return Err(e.to_string());
        }
    };
    let mut doc: Value =
        serde_json::from_slice(&body).map_err(|_| "Invalid registry key response")?;
    doc.get_mut("keys")
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .ok_or_else(|| "Invalid registry keys".into())
}

#[derive(Default)]
struct Results {
    audited: usize,
    valid: usize,
    verified: Vec<Value>,
    invalid: Vec<Value>,
    missing: Vec<Value>,
}

impl Results {
    fn document(&self, include: bool) -> Value {
        let mut report = json!({"invalid":self.invalid,"missing":self.missing});
        if include {
            report["verified"] = json!(self.verified);
        }
        report
    }

    fn attestation_summary(&self, word: &str, include: bool) -> Option<String> {
        let mut text = match self.verified.len() {
            0 => return None,
            1 => format!("1 package has a {word} attestation"),
            count => format!("{count} packages have {word} attestations"),
        };
        if !include {
            text.push_str("\n(use --json --include-attestations to view attestation details)");
        }
        Some(text)
    }

    fn render(
        &mut self,
        json: bool,
        color: bool,
        include: bool,
        start: Instant,
    ) -> Result<(i32, String), String> {
        if self.audited == 0 && self.verified.is_empty() {
            return Err(UNSUPPORTED.into());
        }
        let status = i32::from(!self.invalid.is_empty() || !self.missing.is_empty());
        for items in [&mut self.invalid, &mut self.missing] {
            items.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        }
        if json {
            let output = serde_json::to_string_pretty(&self.document(include)).unwrap();
            return Ok((status, output));
        }
        let mut lines = Vec::new();
        let paint = |s: &str, c: u8| {
            if color {
                format!("\x1b[{c}m{s}\x1b[{}m", if c == 1 { 22 } else { 39 })
            } else {
                s.to_string()
            }
        };
        lines.push(format!(
            "audited {} package{} in {}s",
            self.audited,
            if self.audited > 1 { "s" } else { "" },
            start.elapsed().as_secs()
        ));
        if self.valid > 0 {
            let word = paint("verified", 1);
            if self.valid == 1 {
                lines.push(format!("\n1 package has a {word} registry signature"));
            } else {
                lines.push(format!(
                    "\n{} packages have {word} registry signatures",
                    self.valid
                ));
            }
        }
        if let Some(summary) = self.attestation_summary(&paint("verified", 1), include) {
            lines.push(format!("\n{summary}"));
        }
        let (attestations, signatures): (Vec<_>, Vec<_>) = self
            .invalid
            .iter()
            .partition(|item| item["code"] == "EATTESTATIONVERIFY");
        for (items, word, article, kind, reason) in [
            (
                self.missing.iter().collect::<Vec<_>>(),
                "missing",
                "a",
                "registry signature",
                " but the registry is providing signing keys",
            ),
            (signatures, "invalid", "an", "registry signature", ""),
            (attestations, "invalid", "an", "attestation", ""),
        ] {
            if items.is_empty() {
                continue;
            }
            let word = paint(word, 91);
            if items.len() == 1 {
                lines.push(format!(
                    "\n1 package has {article} {word} {kind}{reason}:\n"
                ));
            } else {
                lines.push(format!(
                    "\n{} packages have {word} {kind}s{reason}:\n",
                    items.len()
                ));
            }
            for item in items {
                let id = format!(
                    "{}@{}",
                    item["name"].as_str().unwrap(),
                    item["version"].as_str().unwrap()
                );
                lines.push(format!(
                    "{} ({})",
                    paint(&id, 31),
                    item["registry"].as_str().unwrap()
                ));
            }
        }
        if !self.invalid.is_empty() {
            let subject = if self.invalid.len() == 1 {
                "this package since it was"
            } else {
                "these packages since they were"
            };
            lines.push(format!(
                "\nSomeone might have tampered with {subject} published on the registry!"
            ));
        }
        Ok((status, lines.join("\n")))
    }
}
pub(super) fn audit(
    cfg: &Config,
    selection: &super::super::workspaces::Selection,
    args: &[String],
    json: bool,
) -> Result<i32, String> {
    #[cfg(feature = "sigstore-tuf")]
    let provider = verified::Policy::new(cfg.offline(), &selection.args)?;
    #[cfg(feature = "sigstore-tuf")]
    let source = Some(&provider as &dyn TrustProvider);
    #[cfg(not(feature = "sigstore-tuf"))]
    let source = None;
    let warn = |message: &str| eprintln!("mod warn audit {message}");
    let (status, output) = audit_with_provider(cfg, selection, args, json, source, warn)?;
    println!("{output}");
    Ok(status)
}

fn audit_with_provider(
    cfg: &Config,
    selection: &super::super::workspaces::Selection,
    args: &[String],
    json: bool,
    provider: Option<&dyn TrustProvider>,
    mut warn: impl FnMut(&str),
) -> Result<(i32, String), String> {
    if cfg.get("global") == Some("true") {
        return Err("EAUDITGLOBAL: `npm audit signatures` does not support global packages".into());
    }
    let start = Instant::now();
    let root = match &selection.workspace_prefix {
        Some(p) => p.clone(),
        None => super::super::prefix::local_prefix()?,
    };
    let tree = Arborist::new(&root)
        .load_actual()
        .map_err(|e| e.to_string())?;
    let selected = selection.scope(args).dependencies(&tree);
    let flags = tree.calc_dep_flags(Default::default());
    let mut seen = HashSet::new();
    let mut any = false;
    let mut keys_by_registry = BTreeMap::new();
    let mut packs = BTreeMap::new();
    let mut results = Results::default();
    for (loc, source) in tree.inventory.iter() {
        if selected
            .as_ref()
            .is_some_and(|set| !set.is_empty() && !set.contains(loc))
        {
            continue;
        }
        for edge in source.edges_out.values() {
            any = true;
            let Some(node) = edge.to.as_ref().and_then(|loc| tree.inventory.get(loc)) else {
                continue;
            };
            if node.target.is_some()
                || edge.kind == EdgeType::Workspace
                || node.package["inBundle"] == true
            {
                continue;
            }
            if let Some(f) = flags.get(node.location.as_str())
                && cfg.get_all("omit").iter().any(|k| match k.as_str() {
                    "dev" => f.dev,
                    "optional" => f.optional,
                    "peer" => f.peer,
                    _ => false,
                })
            {
                continue;
            }
            let Ok(spec) = modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.spec, &root)
            else {
                continue;
            };
            let spec = spec.sub_spec.as_deref().unwrap_or(&spec);
            if spec.registry != Some(true) || !seen.insert(&node.location) {
                continue;
            }
            let (Some(name), Some(version), Some(escaped)) =
                (&spec.name, &node.version, &spec.escaped_name)
            else {
                continue;
            };
            if modpkg_node_semver::SemVer::parse(version).is_err() {
                continue;
            }
            let registry = cfg.registry_for(name);
            let url = super::super::ping::endpoint(registry, escaped)?;
            let (keys, trusted_keys) = match keys_by_registry.entry(registry) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let mut authenticated = provider.is_some();
                    let public_keys = signing_keys(
                        registry,
                        provider,
                        || {
                            authenticated = false;
                            registry_keys(cfg, registry)
                        },
                        &mut warn,
                    )?;
                    slot.insert((public_keys, authenticated))
                }
                std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
            };
            // Check the exact installed version, irrespective of release-age cutoffs.
            let pack = match packs.entry(url) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let pack = modpkg_pacote::registry::packument(slot.key().as_str(), cfg)?;
                    slot.insert(pack)
                }
                std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
            };
            let package = &pack["versions"][version];
            let id = format!("{name}@{version}");
            if package["name"] != *name
                || package["version"] != *version
                || (!package["_id"].is_null() && package["_id"] != id)
            {
                return Err("EMANIFESTMISMATCH: mismatched registry package identity".into());
            }
            let dist = &package["dist"];
            let verification =
                modpkg_pacote::signatures::verify(package, keys, pack["time"][version].as_str());
            let mut data =
                json!({"name":name,"version":version,"location":node.location,"registry":registry});
            if let Some(i) = dist["integrity"].as_str() {
                data["integrity"] = i.into();
            }
            if let Some(raw) = dist["tarball"].as_str()
                && modpkg_npm_registry_fetch::validate_remote_url(raw).is_ok()
            {
                data["resolved"] = raw.into();
            }
            let dependency_type = || {
                if edge.optional() {
                    "optionalDependencies"
                } else if edge.peer() {
                    "peerDependencies"
                } else if edge.kind == EdgeType::Dev {
                    "devDependencies"
                } else {
                    "dependencies"
                }
            };
            if !keys.is_empty() {
                results.audited += 1;
            }
            if verification.is_ok() && !dist["attestations"].is_null() {
                let provider = provider
                    .ok_or("ENOTSUP: Sigstore attestation verification unavailable")?
                    .attestations(package, *trusted_keys)?;
                let policy = Verification {
                    keys,
                    provider: provider.as_ref(),
                };
                match policy.bundles(cfg, package, version) {
                    Ok(bundles) => {
                        let mut verified = json!({
                            "name":name,"version":version,"location":node.location,
                            "registry":registry,"attestations":dist["attestations"]
                        });
                        if cfg.get("include-attestations") == Some("true") {
                            verified["attestationBundles"] = bundles;
                        }
                        results.verified.push(verified);
                    }
                    Err(e) if e.code == "EATTESTATIONVERIFY" => {
                        data["code"] = e.code.into();
                        if let Some(details) = e.signature_details {
                            // Use a fixed reason rather than exposing provider diagnostics.
                            data["message"] = format!(
                                "{id} failed to verify attestation: artifact signature verification failed"
                            )
                            .into();
                            for field in ["keyid", "signature", "predicateType"] {
                                data[field] = details[field].clone();
                            }
                            data["type"] = dependency_type().into();
                        } else {
                            data["message"] = format!("{id} failed to verify attestation").into();
                        }
                        results.invalid.push(data);
                        continue;
                    }
                    Err(e) => return Err(format!("{}: attestation check failed", e.code)),
                }
            }
            match verification {
                Err(e) if e.code == "EINTEGRITYSIGNATURE" => {
                    data["code"] = e.code.into();
                    data["message"] = e.message.into();
                    data["keyid"] = e.keyid.into();
                    data["signature"] = e.signature.into();
                    data["type"] = dependency_type().into();
                    results.invalid.push(data);
                }
                Err(e) => return Err(e.to_string().escape_default().to_string()),
                Ok(()) if dist["signatures"].as_array().is_some_and(|a| !a.is_empty()) => {
                    results.valid += 1
                }
                Ok(()) if !keys.is_empty() => results.missing.push(data),
                Ok(()) => {}
            }
        }
    }
    if !any {
        return Err("found no installed dependencies to audit".into());
    }
    results.render(
        json,
        cfg.color_for_tty(std::io::stdout().is_terminal()),
        cfg.get("include-attestations") == Some("true"),
        start,
    )
}

#[cfg(test)]
#[path = "../../../tests/support/registry.rs"]
mod registry;
#[cfg(test)]
mod upstream;

#[cfg(test)]
mod tests {
    use super::*;

    // Only the output contract from npm/cli test/lib/commands/audit.js.
    // Supplying report records does not exercise a trust provider.
    #[test]
    fn verified_attestation_details_are_opt_in() {
        let entry = json!({
            "name":"sigstore", "version":"1.0.0",
            "attestations":{"url":"https://registry.invalid/example"},
            "attestationBundles":[{"predicateType":"fixture"}]
        });
        let mut results = Results::default();
        assert_eq!(results.document(true)["verified"], json!([]));
        assert!(results.attestation_summary("verified", false).is_none());
        results.verified.push(entry.clone());
        assert!(results.document(false).get("verified").is_none());
        assert_eq!(results.document(true)["verified"], json!([entry]));
        assert_eq!(
            results.attestation_summary("verified", false).unwrap(),
            "1 package has a verified attestation\n(use --json --include-attestations to view attestation details)"
        );
        assert_eq!(
            results.attestation_summary("verified", true).unwrap(),
            "1 package has a verified attestation"
        );
        results.verified.push(json!({"name":"tuf-js"}));
        assert_eq!(
            results.attestation_summary("verified", true).unwrap(),
            "2 packages have verified attestations"
        );
    }
}

#[test]
fn key_failure_suppresses_unsafe_details() {
    for detail in [
        "Bearer credential",
        "token abc",
        "https://example.test",
        "npm_fixture",
        "keys broke\nsecond line",
        "private@example.test",
    ] {
        assert_eq!(public_failure(&json!({"error":detail})), None);
    }
}
