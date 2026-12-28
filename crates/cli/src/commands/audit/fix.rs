//! Plan in-range repairs on the virtual tree. Keep the outgoing dependency graph
//! fixed and recheck candidate versions against the registry before reporting them.
use super::{AuditReport, Value, json, query};
use modpkg_arborist::{Node, Tree, audit_report::release_age_warning};
use modpkg_config::Config;
use modpkg_node_semver::{Options, Range, SemVer};
use modpkg_npm_package_arg::{Kind, resolve};
use modpkg_npm_pick_manifest::pick_manifest;
use modpkg_pacote::registry::{packument, pick_options};
use std::{collections::HashSet, path::Path};

fn constraints(tree: &Tree, node: &Node) -> Option<Vec<Range>> {
    if node.edges_in.is_empty() || node.package["inBundle"] == true {
        return None;
    }
    node.edges_in
        .iter()
        .map(|(location, name)| {
            let incoming = tree.inventory.get(location)?.edges_out.get(name)?;
            let request = resolve(Some(name), &incoming.spec, Path::new(".")).ok()?;
            let target = request.sub_spec.as_deref().unwrap_or(&request);
            if target.kind != Kind::Range || target.name.as_deref() != Some(node.package_name()) {
                return None;
            }
            Range::parse(&target.raw_spec).ok()
        })
        .collect()
}

pub(super) fn choose(
    tree: &Tree,
    node: &Node,
    pack: &Value,
    avoid: &[Range],
    opts: &modpkg_npm_pick_manifest::Options,
) -> Option<String> {
    let current = SemVer::parse(node.version.as_deref()?).ok()?;
    let compatible = Range::parse(&format!("^{current}")).ok()?;
    let requirements = constraints(tree, node)?;
    let mut candidates: Vec<_> = pack["versions"]
        .as_object()?
        .iter()
        .filter_map(|(v, pkg)| {
            let version = SemVer::parse(v).ok()?;
            if version <= current
                || !compatible.test(&version)
                || !version.prerelease.is_empty()
                || requirements.iter().any(|r| !r.test(&version))
                || avoid.iter().any(|r| r.test(&version))
                || pkg["name"] != node.package_name()
                || pkg["version"] != *v
                || pkg["deprecated"].as_str().is_some_and(|s| !s.is_empty())
                || [
                    "dependencies",
                    "optionalDependencies",
                    "peerDependencies",
                    "peerDependenciesMeta",
                    "bundleDependencies",
                    "bundledDependencies",
                ]
                .iter()
                .any(|k| node.package[*k] != pkg[*k])
            {
                return None;
            }
            Some((version, v))
        })
        .collect();
    candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .find_map(|(_, v)| pick_manifest(pack, v, opts).ok().map(|_| v.to_owned()))
}

pub(super) enum Mode {
    Report,
    Preview,
    Apply,
}

pub(super) fn plan(
    cfg: &Config,
    tree: &mut Tree,
    bulk: &Value,
    initial: &Value,
    level: usize,
    mode: Mode,
) -> Result<(Value, bool), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut proposed = Vec::new();
    let mut details = initial.clone();
    let mut blocked = Vec::new();
    let report_only = matches!(mode, Mode::Report);
    for (name, item) in initial["vulnerabilities"].as_object().unwrap() {
        let detail = &mut details["vulnerabilities"][name];
        if item["range"] == "*" {
            detail["fixAvailable"] = false.into();
            continue;
        }
        let locations = item["nodes"].as_array().unwrap();
        let nodes = locations
            .iter()
            .filter_map(|loc| tree.inventory.get(loc.as_str()?))
            .filter(|node| constraints(tree, node).is_some())
            .collect::<Vec<_>>();
        if nodes.is_empty() || (report_only && nodes.len() != locations.len()) {
            continue;
        }
        let target = resolve(Some(name), "*", Path::new(".")).map_err(|e| e.to_string())?;
        let escaped = target.escaped_name.ok_or("EAUDIT: invalid package name")?;
        let url = super::super::ping::endpoint(cfg.registry_for(name), &escaped)?;
        let pack = match packument(url.as_str(), cfg) {
            Ok(doc) => doc,
            Err(_) if report_only => continue,
            Err(e) => return Err(e),
        };
        if pack["name"] != *name || !pack["versions"].is_object() {
            return Err("EAUDIT: invalid registry metadata".into());
        }
        let opts = pick_options(cfg, name)?;
        let avoid = bulk[name]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                Range::parse_with(
                    a["vulnerable_versions"].as_str().unwrap(),
                    Options {
                        loose: true,
                        include_prerelease: true,
                    },
                )
                .map_err(|_| "EAUDIT: invalid advisory range")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut available = true;
        for node in nodes {
            if let Some(v) = choose(tree, node, &pack, &avoid, &opts) {
                if report_only {
                    continue;
                }
                let manifest = if matches!(mode, Mode::Apply) {
                    Some(modpkg_pacote::registry::from_packument(
                        &pack, name, &v, &opts,
                    )?)
                } else {
                    None
                };
                proposed.push((node.clone(), v, manifest));
            } else if let Some(before) = opts.before
                && let Some(version) = choose(
                    tree,
                    node,
                    &pack,
                    &avoid,
                    &modpkg_npm_pick_manifest::Options {
                        before: None,
                        ..opts.clone()
                    },
                )
            {
                if detail["fixBlockedByReleaseAge"].is_null() {
                    let date = chrono::DateTime::from_timestamp_millis(before)
                        .map(|v| v.date_naive().to_string())
                        .ok_or("EAUDIT: invalid release-age cutoff")?;
                    blocked.push(release_age_warning(name, &version, &date));
                }
                let cutoff = chrono::DateTime::from_timestamp_millis(before)
                    .map(|date| date.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                detail["fixBlockedByReleaseAge"] = json!({"version":version,"before":cutoff});
            } else {
                available = false;
            }
        }
        detail["fixAvailable"] = available.into();
        if report_only && let Some(versions) = pack["versions"].as_object() {
            let mut matching = versions.keys().filter(|version| {
                SemVer::parse(version).is_ok_and(|v| avoid.iter().any(|r| r.test(&v)))
            });
            if let Some(version) = matching.next()
                && matching.next().is_none()
            {
                detail["range"] = version.clone().into();
            }
        }
    }
    if report_only {
        return Ok((details, false));
    }
    for message in &blocked {
        eprintln!("mod warn audit {message}");
    }
    for (node, v, manifest) in &proposed {
        let mut next = node.clone();
        if let Some(manifest) = manifest {
            next.package = manifest.clone();
        }
        next.version = Some(v.clone());
        next.package["version"] = v.clone().into();
        tree.inventory.add(next);
    }
    let mut changes = vec![];
    if !proposed.is_empty() {
        let projected = AuditReport::new(tree, cfg.get_all("omit"));
        let verification = query(cfg, &projected)?;
        let (checked, _) = projected
            .report(&verification, level)
            .map_err(|e| e.to_string())?;
        let rejected = checked["vulnerabilities"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|v| v["nodes"].as_array().unwrap())
            .filter_map(Value::as_str)
            .collect::<HashSet<_>>();
        for (old, version, _) in proposed {
            if rejected.contains(old.location.as_str()) {
                tree.inventory.add(old);
                continue;
            }
            let path = cwd.join(&old.location);
            changes.push(json!({"from":{"name":old.name,"version":old.version,"path":path},"to":{"name":old.name,"version":version,"path":path}}));
        }
    }
    let (mut report, fail) = AuditReport::new(tree, cfg.get_all("omit"))
        .report(bulk, level)
        .map_err(|e| e.to_string())?;
    for item in report["vulnerabilities"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        item["fixAvailable"] = false.into();
        if let Some(name) = item["name"].as_str()
            && let Some(reason) = details["vulnerabilities"][name].get("fixBlockedByReleaseAge")
        {
            item["fixBlockedByReleaseAge"] = reason.clone();
            item["fixAvailable"] = true.into();
        }
    }
    let remaining = report["vulnerabilities"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, item)| !item["fixBlockedByReleaseAge"].is_null())
        .map(|(name, _)| name.escape_default().to_string())
        .collect::<Vec<_>>();
    if !remaining.is_empty() {
        eprintln!(
            "mod warn audit {} package(s) left at a vulnerable version because a fix is newer than the release-age cutoff: {}.\nAdd the package to min-release-age-exclude, or relax min-release-age or before, to install the fix.",
            remaining.len(),
            remaining.join(", ")
        );
    }
    let funding = if cfg.get("fund") == Some("false") {
        json!(0)
    } else {
        modpkg_libnpmfund::read_tree(tree)?["length"].clone()
    };
    Ok((
        json!({"added":0,"add":[],"removed":0,"remove":[],"changed":changes.len(),"change":changes,"audited":tree.inventory.iter().len(),"funding":funding,"audit":report}),
        fail || !blocked.is_empty(),
    ))
}
