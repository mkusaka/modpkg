//! Plan in-range repairs on the virtual tree. Keep the outgoing dependency graph
//! fixed and recheck candidate versions against the registry before reporting them.
use super::{AuditReport, Value, json, query};
use modpkg_arborist::{Node, Tree};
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

fn choose(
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

pub(super) fn plan(
    cfg: &Config,
    tree: &mut Tree,
    bulk: &Value,
    initial: &Value,
    level: usize,
    apply: bool,
) -> Result<(Value, bool), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut proposed = Vec::new();
    for (name, item) in initial["vulnerabilities"].as_object().unwrap() {
        let locations = item["nodes"].as_array().unwrap();
        let nodes = locations
            .iter()
            .filter_map(|loc| tree.inventory.get(loc.as_str()?))
            .filter(|node| constraints(tree, node).is_some())
            .collect::<Vec<_>>();
        if nodes.is_empty() {
            continue;
        }
        let target = resolve(Some(name), "*", Path::new(".")).map_err(|e| e.to_string())?;
        let escaped = target.escaped_name.ok_or("EAUDIT: invalid package name")?;
        let url = super::super::ping::endpoint(cfg.registry_for(name), &escaped)?;
        let pack = packument(url.as_str(), cfg)?;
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
        for node in nodes {
            if let Some(v) = choose(tree, node, &pack, &avoid, &opts) {
                let manifest = if apply {
                    Some(modpkg_pacote::registry::from_packument(
                        &pack, name, &v, &opts,
                    )?)
                } else {
                    None
                };
                proposed.push((node.clone(), v, manifest));
            }
        }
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
    }
    let funding = if cfg.get("fund") == Some("false") {
        json!(0)
    } else {
        modpkg_libnpmfund::read_tree(tree)?["length"].clone()
    };
    Ok((
        json!({"added":0,"add":[],"removed":0,"remove":[],"changed":changes.len(),"change":changes,"audited":tree.inventory.iter().len(),"funding":funding,"audit":report}),
        fail,
    ))
}
