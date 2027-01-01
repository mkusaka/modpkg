//! A single removed direct registry leaf. The final ideal lock, the original
//! public lock, the live hidden lock and the private verified archives must
//! all describe exactly the same surviving packages.
use super::*;
use std::os::unix::ffi::OsStrExt;

fn simple_bins(value: &Value, package: &str) -> Option<BTreeMap<String, PathBuf>> {
    let mut bins = BTreeMap::new();
    if value.is_null() {
        return Some(bins);
    }
    for (name, value) in value.as_object()? {
        let raw = value.as_str()?;
        let rel = raw.strip_prefix("./").unwrap_or(raw);
        if !valid_part(name) || !rel.split('/').all(valid_part) {
            return None;
        }
        bins.insert(name.clone(), Path::new("..").join(package).join(rel));
    }
    Some(bins)
}

// The previous non-last-launcher policy remains unchanged. A sole last
// launcher is admitted only as a separately marked, exact scope transition.
fn bin_retirement(
    has_bin: bool,
    retired: &BTreeMap<String, PathBuf>,
    bins: &BTreeMap<String, PathBuf>,
) -> Option<bool> {
    if has_bin == bins.is_empty()
        || retired
            .iter()
            .any(|(name, target)| bins.get(name) != Some(target))
    {
        return None;
    }
    let last = has_bin && retired.len() == 1 && retired == bins;
    if retired.len() > 1
        || (has_bin && (retired.is_empty() || (retired.len() == bins.len() && !last)))
    {
        return None;
    }
    Some(last)
}

fn equivalent_map(a: &Value, b: &Value) -> bool {
    a == b
        || ((a.is_null() || a.as_object().is_some_and(|v| v.is_empty()))
            && (b.is_null() || b.as_object().is_some_and(|v| v.is_empty())))
}

fn narrow_package(v: &Value) -> bool {
    v["resolved"]
        .as_str()
        .is_some_and(|s| s.starts_with("https://"))
        && v["integrity"].as_str().is_some_and(|s| {
            s.starts_with("sha512-") && !s.contains(char::is_whitespace) && !s.contains('?')
        })
        && [
            "link",
            "inBundle",
            "bundledDependencies",
            "bundleDependencies",
            "patched",
            "packageExtensionsApplied",
            "hasInstallScript",
        ]
        .iter()
        .all(|f| v[*f].is_null())
}

fn verify_install(
    node: &Node,
    path: &Path,
    verify: &super::super::VerifyContent<'_>,
) -> Option<()> {
    let package = read_manifest(path).ok()?;
    let locked = &node.package;
    if package["name"].as_str()? != node.name
        || package["version"] != locked["version"]
        || ["preinstall", "install", "postinstall", "prepare"]
            .iter()
            .any(|name| !package["scripts"][*name].is_null())
        || [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
        ]
        .iter()
        .any(|key| !equivalent_map(&package[*key], &locked[*key]))
        || ["os", "cpu", "libc"]
            .iter()
            .any(|key| package[*key] != locked[*key])
        || simple_bins(&package["bin"], &node.name)? != simple_bins(&locked["bin"], &node.name)?
        || !package["bundledDependencies"].is_null()
        || !package["bundleDependencies"].is_null()
    {
        return None;
    }
    check_supported(&package).ok()?;
    modpkg_pacote::extracted::matches_install(pinned_content(node, verify)?, path)
        .ok()?
        .then_some(())
}

fn new_table_only_deletes_leaf<'a>(
    tree: &'a Tree,
    public: &serde_json::Map<String, Value>,
) -> Option<(&'a str, String)> {
    let old = &tree.original.as_ref()?.packages;
    let new_root = &tree.root()?.package;
    let prev = old.get("")?;
    let old_dev = prev["devDependencies"].as_object()?;
    let new_dev = new_root["devDependencies"].as_object()?;
    if old_dev.len() != new_dev.len() + 1
        || new_dev.is_empty()
        || new_dev.iter().any(|(k, v)| old_dev.get(k) != Some(v))
    {
        return None;
    }
    let removed = old_dev
        .keys()
        .find(|name| !new_dev.contains_key(*name))?
        .as_str();
    let spec = old_dev[removed].as_str()?;
    if !valid_part(removed) || spec.starts_with("npm:") || public.len() + 1 != old.len() {
        return None;
    }
    let loc = format!("node_modules/{removed}");
    let mut root = prev.clone();
    root["devDependencies"].as_object_mut()?.remove(removed)?;
    if public.get("") != Some(&root)
        || public.contains_key(&loc)
        || public
            .iter()
            .any(|(k, v)| !k.is_empty() && old.get(k) != Some(v))
    {
        return None;
    }
    Some((removed, loc))
}

fn exact_registry_archive(locked: &Value, registry: &str, name: &str) -> bool {
    let Some(version) = locked["version"].as_str() else {
        return false;
    };
    let leaf = name.rsplit('/').next().unwrap_or("");
    narrow_package(locked)
        && locked["resolved"].as_str()
            == Some(format!("{registry}{name}/-/{leaf}-{version}.tgz").as_str())
}

/// Use the same graph-derived registry names as a live install. Neither the
/// directory, tarball URL, nor the archived package's name is an authority.
fn prior_direct_identity(
    previous: &Tree,
    registry: &str,
    location: &str,
    removed: &str,
    request: &str,
) -> Option<Vec<String>> {
    let node = previous.inventory.get(location)?;
    if !exact_registry_archive(&node.package, registry, removed) {
        return None;
    }
    let [(from, key)] = node.edges_in.as_slice() else {
        return None;
    };
    if !from.is_empty()
        || key != removed
        || node.target.is_some()
        || node.package_name() != removed
        || !node.errors.is_empty()
    {
        return None;
    }
    let edge = previous.root()?.edges_out.get(removed)?;
    if edge.kind != crate::EdgeType::Dev
        || edge.to.as_deref() != Some(location)
        || edge.raw_spec != request
        || edge.spec != request
        || edge.override_key.is_some()
        || !previous.edge_valid(edge)
    {
        return None;
    }
    let parsed = modpkg_npm_package_arg::resolve(Some(removed), request, Path::new(".")).ok()?;
    if parsed.registry != Some(true)
        || parsed.name.as_deref() != Some(removed)
        || !matches!(
            parsed.kind,
            modpkg_npm_package_arg::Kind::Version | modpkg_npm_package_arg::Kind::Range
        )
    {
        return None;
    }
    let names = previous.registry_package_names(node);
    (names.as_slice() == [removed]).then_some(names)
}

pub(super) fn prepare(
    arb: &Arborist,
    tree: &Tree,
    flags: &IndexMap<&str, Flags>,
    inert: &IndexSet<String>,
    verify: &super::super::VerifyContent<'_>,
    batch_size: usize,
) -> Option<Plan> {
    let original = tree.original.as_ref()?;
    let manifest = &tree.root()?.package;
    let prev = original.packages.get("")?;
    if arb.install_strategy() != crate::InstallStrategy::Hoisted
        || !(2..=3).contains(&original.version)
        || original.packages.len() > 2048
        || prev["devDependencies"].as_object()?.len()
            != manifest["devDependencies"].as_object()?.len() + 1
        || [
            "overrides",
            "workspaces",
            "bundledDependencies",
            "bundleDependencies",
            "patchedDependencies",
            "packageExtensions",
        ]
        .iter()
        .any(|key| !manifest[*key].is_null())
    {
        return None;
    }
    if !arb
        .path
        .join("npm-shrinkwrap.json")
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return None;
    }
    let public = tree.lockfile_v3().ok()?;
    let (removed, loc) = new_table_only_deletes_leaf(tree, public["packages"].as_object()?)?;
    let leaf = original.packages.get(&loc)?;
    if leaf["dev"] != true
        || !narrow_package(leaf)
        || [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
        ]
        .iter()
        .any(|key| !equivalent_map(&leaf[*key], &Value::Null))
        || tree.inventory.get(&loc).is_some()
    {
        return None;
    }
    let mut removed_node = Node::new(&loc, leaf.clone()).ok()?;
    let request = prev["devDependencies"][removed].as_str()?;
    let spec = modpkg_npm_package_arg::resolve(Some(removed), request, &arb.path).ok()?;
    if !matches!(
        spec.kind,
        modpkg_npm_package_arg::Kind::Version | modpkg_npm_package_arg::Kind::Range
    ) || removed_node.package_name() != removed
        || !modpkg_node_semver::satisfies(leaf["version"].as_str()?, request)
    {
        return None;
    }
    let current = arb.path.join("node_modules");
    let mut stamps = BTreeMap::from([(current.clone(), stamp(&current)?)]);
    for name in ["package.json", "package-lock.json"] {
        let path = arb.path.join(name);
        let md = path.symlink_metadata().ok()?;
        if !md.is_file() || md.nlink() != 1 {
            return None;
        }
        stamps.insert(path.clone(), metadata_stamp(&md));
        let disk: Value = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        if name == "package-lock.json" {
            if disk["lockfileVersion"].as_u64()? != original.version
                || disk["packages"].as_object()? != &original.packages
            {
                return None;
            }
        } else if disk != *manifest {
            return None;
        }
    }
    let hidden = current.join(LOCK);
    let sm = hidden.symlink_metadata().ok()?;
    if !sm.is_file() || sm.nlink() != 1 {
        return None;
    }
    stamps.insert(hidden.clone(), metadata_stamp(&sm));
    let mut old: Value = serde_json::from_slice(&fs::read(&hidden).ok()?).ok()?;
    if old["packages"].as_object_mut()?.remove(&loc).as_ref() != Some(leaf) {
        return None;
    }
    let desired = tree.hidden_lockfile_for(flags, inert).ok()?;
    if old != desired {
        return None;
    }
    let desired = desired["packages"].as_object()?;
    if desired.is_empty() || desired.len() > 128 {
        return None;
    }
    if arb.cache_only_retired_registry {
        // The previous public table and live hidden lock were both checked
        // above. Rehydrate their old edges without substituting the new root
        // manifest, which deliberately no longer declares this package.
        // No graph/registry failure is converted into download permission.
        let previous = arb.read_virtual_shared(original.clone(), None).ok()?;
        removed_node.registry_names =
            prior_direct_identity(&previous, arb.registry(), &loc, removed, request)?;
    }
    let mut live = installed_packages(&current, Some(&mut stamps))?;
    let has_bin = live.remove(".bin");
    let mut bins = BTreeMap::new();
    let mut checked = Vec::with_capacity(desired.len() + 1);
    for (location, locked) in desired.iter().chain(std::iter::once((&loc, leaf))) {
        let name = location.strip_prefix("node_modules/")?;
        if !top_level(name) || !live.remove(name) || original.packages.get(location) != Some(locked)
        {
            return None;
        }
        // Prove the specific registry source as well as the tarball SRI. Nonstandard
        // tarball naming (and custom, credentialed or aliased URLs) is not this case.
        if !exact_registry_archive(locked, arb.registry(), name) {
            return None;
        }
        let node = if location == &loc {
            &removed_node
        } else {
            tree.inventory.get(location)?
        };
        if node.target.is_some() || node.package_name() != name || !node.errors.is_empty() {
            return None;
        }
        for (key, target) in simple_bins(&locked["bin"], name)? {
            if bins.insert(key, target).is_some() {
                return None;
            }
        }
        let path = current.join(name);
        let md = path.symlink_metadata().ok()?;
        if !md.is_dir() || md.mode() & 0o7777 != 0o755 {
            return None;
        }
        stamps.insert(path.clone(), metadata_stamp(&md));
        record_payload(&path, &mut stamps, None)?;
        checked.push((node, path));
    }
    if !live.is_empty() || has_bin == bins.is_empty() {
        return None;
    }
    let retired = simple_bins(&leaf["bin"], removed)?;
    let last_launcher = bin_retirement(has_bin, &retired, &bins)?;
    if has_bin {
        let directory = current.join(".bin");
        let md = directory.symlink_metadata().ok()?;
        if !md.is_dir()
            || md.mode() & 0o7777 != 0o755
            || names(&directory)? != bins.keys().cloned().collect()
        {
            return None;
        }
        stamps.insert(directory.clone(), metadata_stamp(&md));
        for (key, target) in &bins {
            let path = directory.join(key);
            let bs = path.symlink_metadata().ok()?;
            if !bs.is_symlink()
                || bs.nlink() != 1
                || fs::read_link(&path).ok()?.as_os_str().as_bytes()
                    != target.as_os_str().as_bytes()
                || !directory.join(target).symlink_metadata().ok()?.is_file()
            {
                return None;
            }
            stamps.insert(path, metadata_stamp(&bs));
        }
    }
    let device = stamps.get(&current)?.0;
    if stamps.values().any(|s| s.0 != device) {
        return None;
    }
    let mut scheduler = super::super::scheduler::Scheduler::verification(batch_size);
    for batch in checked.chunks(batch_size) {
        if scheduler
            .run(batch, &|node, path| {
                verify_install(node, path, verify)
                    .ok_or_else(|| Error::new("ESTALE", &node.location))
            })
            .iter()
            .any(Result::is_err)
        {
            return None;
        }
    }
    let launcher = retired.keys().next().map(|name| format!(".bin/{name}"));
    let mut edits = BTreeMap::from([(removed.into(), Edit::Retire)]);
    if let Some(name) = &launcher {
        edits.insert(name.clone(), Edit::Retire);
    }
    Some(Plan {
        nested: None,
        create: BTreeSet::new(),
        edits,
        stamps,
        launcher,
        last_launcher,
    })
}

#[cfg(test)]
mod retired_identity {
    use super::*;
    use serde_json::json;

    const REGISTRY: &str = "https://registry.npmjs.org/";

    #[test]
    fn last_launcher_retirement_is_an_exact_owned_scope_special_case() {
        let map = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(name, target)| ((*name).to_owned(), PathBuf::from(target)))
                .collect::<BTreeMap<_, _>>()
        };
        let empty = map(&[]);
        let one = map(&[("tool", "../retired/asset")]);
        let both = map(&[("tool", "../retired/asset"), ("other", "../kept/bin")]);
        let changed = map(&[("tool", "../different/asset")]);
        assert_eq!(bin_retirement(false, &empty, &empty), Some(false));
        assert_eq!(bin_retirement(true, &one, &both), Some(false));
        assert_eq!(bin_retirement(true, &one, &one), Some(true));
        assert_eq!(bin_retirement(true, &both, &both), None);
        assert_eq!(bin_retirement(true, &empty, &one), None);
        assert_eq!(bin_retirement(true, &changed, &one), None);
        assert_eq!(bin_retirement(false, &one, &one), None);
        assert_eq!(bin_retirement(true, &empty, &empty), None);
    }

    fn prior(name: &str, spec: &str, kind: &str, mutate: impl FnOnce(&mut Value)) -> Tree {
        let mut data = json!({"lockfileVersion":3,"packages":{
            "":{"name":"app","version":"1.0.0",(kind):{(name):spec}},
            (format!("node_modules/{name}")):{
                "version":"1.0.0","dev":true,
                "integrity":modpkg_ssri::from_data(b"archive","sha512").unwrap().to_string(),
                "resolved":format!("{REGISTRY}{name}/-/{}-1.0.0.tgz",name.rsplit('/').next().unwrap())
            }
        }});
        mutate(&mut data["packages"]);
        Arborist::load_from_shrinkwrap(crate::Shrinkwrap::from_json(data).unwrap(), None).unwrap()
    }

    #[test]
    fn derives_only_a_matching_direct_registry_identity_including_scopes() {
        for name in ["abbrev", "@example/scope-leaf"] {
            let tree = prior(name, "^1.0.0", "devDependencies", |_| {});
            let location = format!("node_modules/{name}");
            assert_eq!(
                prior_direct_identity(&tree, REGISTRY, &location, name, "^1.0.0"),
                Some(vec![name.to_owned()])
            );
            assert!(prior_direct_identity(&tree, REGISTRY, &location, name, "*").is_none());
            assert!(prior_direct_identity(
                &tree,
                "https://mirror.invalid/",
                &location,
                name,
                "^1.0.0"
            )
            .is_none());
        }
    }

    #[test]
    fn rejects_ambiguous_alias_non_dev_stale_or_untrusted_prior_provenance() {
        for (spec, kind) in [
            ("npm:abbrev@1.0.0", "devDependencies"),
            ("npm:other@1", "devDependencies"),
            ("^2", "devDependencies"),
            ("file:../abbrev", "devDependencies"),
            ("^1", "dependencies"),
        ] {
            let tree = prior("abbrev", spec, kind, |_| {});
            assert!(
                prior_direct_identity(&tree, REGISTRY, "node_modules/abbrev", "abbrev", spec)
                    .is_none()
            );
        }
        for what in [
            "another-edge",
            "different-origin",
            "missing-pin",
            "different-name",
        ] {
            let tree = prior("abbrev", "^1", "devDependencies", |p| match what {
                "another-edge" => {
                    p[""]["dependencies"] = json!({"consumer":"1.0.0"});
                    p["node_modules/consumer"] =
                        json!({"version":"1.0.0","dependencies":{"abbrev":"^1"}});
                }
                "different-origin" => {
                    p["node_modules/abbrev"]["resolved"] =
                        json!("https://other.invalid/abbrev/-/abbrev-1.0.0.tgz")
                }
                "missing-pin" => {
                    p["node_modules/abbrev"]
                        .as_object_mut()
                        .unwrap()
                        .remove("integrity");
                }
                "different-name" => p["node_modules/abbrev"]["name"] = json!("other"),
                _ => unreachable!(),
            });
            assert!(
                prior_direct_identity(&tree, REGISTRY, "node_modules/abbrev", "abbrev", "^1")
                    .is_none(),
                "{what}"
            );
        }
    }
}
