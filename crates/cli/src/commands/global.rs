//! The global strategy keeps dependencies inside each installed package.
//! Stage a complete isolated project before moving a package into the prefix.
mod builtin;
mod report;
mod retained;
use crate::utils::exit_handler::ExitHandler;
use modpkg_arborist::{Arborist, Error};
use modpkg_bin_links::{BinLinks, bin_target, get_paths};
use modpkg_config::{Config, Source};
use modpkg_npm_package_arg::{Kind, PackageSpec, npa};
use modpkg_package_json::PackageJson;
use report::Report;
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
fn io_error(e: io::Error) -> String {
    e.to_string()
}

// npm checks global executable conflicts before extraction and rebuild.
// Check again at publication in case the archive or prefix changed.
fn check_global_bins(
    target: &Path,
    manifest: &serde_json::Value,
    previous: Option<&serde_json::Value>,
) -> Result<(), String> {
    use modpkg_bin_links::{LinkRequest, Platform, owned_paths};

    if bin_target(target, true).map_err(io_error)?.is_symlink() {
        return Err("EINVALIDLOCATION: global bin symlink".into());
    }
    let owned = previous
        .map(|old| owned_paths(target, old))
        .transpose()
        .map_err(io_error)?
        .unwrap_or_default();
    let request = LinkRequest::new(target, manifest, true, true, false).unwrap();
    for plan in request.link_bins(Platform::native()).map_err(io_error)? {
        for file in plan.files {
            if owned.contains(&file) {
                continue;
            }
            match file.symlink_metadata() {
                Ok(_) => return Err(format!("EEXIST: {}", file.display())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(io_error(e)),
            }
        }
    }
    Ok(())
}

// A versionless directory cannot be identified by a version number.
// Accept an exact replay without retiring the existing directory. Never
// follow links or overwrite unrelated files in a user-managed prefix.
fn identical_payload(source: &Path, installed: &Path) -> io::Result<bool> {
    let original = source.symlink_metadata()?;
    let current = installed.symlink_metadata()?;
    if original.is_file() && current.is_file() {
        return Ok(original.len() == current.len() && fs::read(source)? == fs::read(installed)?);
    }
    if !original.is_dir() || !current.is_dir() {
        return Ok(false);
    }
    let mut existing = fs::read_dir(installed)?;
    for item in fs::read_dir(source)? {
        let item = item?;
        if existing.next().transpose()?.is_none() {
            return Ok(false);
        }
        if !identical_payload(&item.path(), &installed.join(item.file_name()))? {
            return Ok(false);
        }
    }
    Ok(existing.next().is_none())
}

/// A missing npm link source uses the invoking project's script policy.
/// Ordinary global installs resolve policy in their isolated staging root.
pub(super) fn install_for(
    cfg: &Config,
    base: &Path,
    spec: &str,
    dry: bool,
    link_project: Option<&Path>,
) -> Result<(String, bool), String> {
    let action = Refresh::Install("install");
    install_tree(cfg, base, spec, dry, link_project, action, None)
}

enum Refresh {
    Install(&'static str),
    // Read-only first pass of a strict multi-package install.
    Preflight,
    Upgrade(modpkg_node_semver::SemVer),
    Standalone,
    All,
    NamedComplete,
    Named(std::collections::BTreeSet<(String, String)>),
}

fn install_tree(
    cfg: &Config,
    base: &Path,
    spec: &str,
    dry: bool,
    link_project: Option<&Path>,
    mut refresh: Refresh,
    mut report: Option<&mut Report>,
) -> Result<(String, bool), String> {
    let preflight = matches!(refresh, Refresh::Preflight);
    let dry = dry || preflight;
    if spec.is_empty() {
        return Err(super::help::usage_error("install", ""));
    }
    let arg = npa(spec, Path::new(".")).map_err(super::install::argument_error)?;
    if link_project.is_some() {
        super::link::registry_name(&arg)?;
    }
    super::install::check_root_source(cfg, &arg)?;
    // npm aliases use the requested name for the slot and the registry
    // name for the installed package. A different alias target is not a
    // recognized installation of the requested package.
    let alias = arg.sub_spec.as_ref().and_then(|sub| sub.name.as_deref());
    let mut versionless = false;
    let (name, request, file) = match arg.kind {
        Kind::Directory => {
            let source = Path::new(arg.fetch_spec.as_deref().ok_or("Missing directory")?);
            let mut package = super::pkg::load_for_normalize(source)?;
            super::link::check_directory(&package.content, cfg)?;
            let bins = cfg.get("bin-links") != Some("false");
            let modules = base.join("node_modules");
            let (name, added) = super::link::place_with_status(source, &modules, true, bins, dry)?;
            let path = modules.join(&name);
            if !added && bins {
                super::link::expand_directory_bins(&mut package)?;
            }
            let manifest = &package.content;
            let version = manifest["version"].as_str();
            // Arborist's diff treats a missing executable as a change even
            // when the link target and package version still match.
            let repair = !added
                && bins
                && get_paths(&path, manifest, true, true)
                    .map_err(io_error)?
                    .iter()
                    .any(|bin| !bin.exists());
            if repair {
                check_global_bins(&path, manifest, Some(manifest))?;
                if !dry {
                    BinLinks::default()
                        .link(&path, manifest, true, true, false)
                        .map_err(io_error)?;
                }
            }
            if let Some(report) = report {
                report.funding(&name, version, manifest);
                if added || repair {
                    report.directory(path, &name, version, repair);
                }
            }
            return Ok((name, false));
        }
        Kind::File => {
            let (source, bytes) = Arborist::resolve_global_archive(Path::new("."), &arg.raw_spec)
                .map_err(|e| e.to_string())?;
            versionless = source.version.is_none();
            (source.name, "file:source.tgz".to_string(), Some(bytes))
        }
        Kind::Tag | Kind::Range | Kind::Version | Kind::Alias => {
            // A registry preview skips mkdir. npm resolves the physical
            // global root first and reports the first missing component.
            if dry && !preflight && !base.try_exists().map_err(io_error)? {
                let mut missing = base;
                while let Some(parent) = missing.parent() {
                    if parent.try_exists().map_err(io_error)? {
                        break;
                    }
                    missing = parent;
                }
                return Err(format!(
                    "ENOENT: no such file or directory, lstat '{}'",
                    missing.display()
                ));
            }
            let name = arg.name.ok_or("Missing package name")?;
            let request = if spec == name {
                cfg.get("tag").unwrap_or("latest").to_owned()
            } else {
                arg.raw_spec
            };
            (name, request, None)
        }
        _ => return Err("ENOTSUP: expected a registry package or a local tarball".into()),
    };
    if let Some(report) = &mut report {
        report.flush_directories();
    }
    super::link::check(&name)?;
    let expected_name = alias.unwrap_or(&name);
    let modules = base.join("node_modules");
    let target = modules.join(&name);
    let parent = target.parent().ok_or("Invalid package path")?;
    if modules.is_symlink() || parent.is_symlink() {
        return Err(format!("EEXIST: {}", target.display()));
    }
    // A global re-install always uses the shallow layout. Only retire a
    // recognized installation, never an arbitrary directory or npm link.
    let previous = match target.symlink_metadata() {
        Ok(meta)
            if meta.is_dir()
                && target
                    .join("package.json")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file()) =>
        {
            let old = PackageJson::load(&target)?.content;
            let recognized = if versionless {
                old.get("version").is_none()
            } else {
                old["version"]
                    .as_str()
                    .is_some_and(|v| modpkg_node_semver::SemVer::parse(v).is_ok())
            };
            if old["name"] != expected_name || !recognized {
                return Err(format!("EEXIST: {}", target.display()));
            }
            Some(old)
        }
        Ok(_) => return Err(format!("EEXIST: {}", target.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_error(e)),
    };
    if link_project.is_some() && previous.is_some() {
        return Err(format!("EEXIST: {}", target.display()));
    }
    if !dry {
        super::link::directory(base)?;
    }
    let temp = if dry {
        tempfile::tempdir()
    } else {
        tempfile::tempdir_in(base)
    }
    .map_err(io_error)?;
    let dir = temp.path();
    if let Some(bytes) = file {
        fs::write(dir.join("source.tgz"), bytes).map_err(io_error)?;
    }
    let root = json!({"private":true,"dependencies":{&name:request}});
    fs::write(dir.join("package.json"), root.to_string()).map_err(io_error)?;
    use crate::utils::resolve_allow_scripts::{Mode, policy};
    let rules = match link_project {
        Some(project) => policy(cfg, project, Mode::Project)?,
        None => policy(cfg, dir, Mode::Global)?,
    };
    let arb = Arborist::new_global(dir, &[])
        .map_err(|e| e.to_string())?
        .with_script_policy(rules)
        .with_prefer_dedupe(cfg.get("prefer-dedupe") == Some("true"))
        .with_strict_peer_deps(super::ci::strict_peers(cfg))
        .with_force_peer_deps(cfg.get("force") == Some("true"))
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"));
    let extract = |node: &modpkg_arborist::Node, dest: &Path| {
        if node.package["resolved"] == "file:source.tgz"
            && node.location == format!("node_modules/{name}")
            && request == "file:source.tgz"
        {
            let bytes = modpkg_pacote::file::tarball(
                dir,
                "file:source.tgz",
                node.package["integrity"]
                    .as_str()
                    .ok_or_else(|| Error::new("EINTEGRITY", &name))?,
            )
            .map_err(|e| Error::new("EFETCH", e.to_string()))?;
            modpkg_pacote::extract(&bytes, dest).map_err(super::ci::archive_error)
        } else {
            super::ci::extract_node(cfg, &root, node, dest)
        }
    };
    let ideal = arb
        .build_ideal_tree_with_bundles(
            root.clone(),
            None,
            &[],
            |edge| {
                if edge.from.is_empty() && edge.spec == "file:source.tgz" {
                    return modpkg_pacote::file::global_manifest(dir, &edge.spec)
                        .map_err(Error::archive_manifest);
                }
                modpkg_pacote::registry::manifest(cfg, &edge.name, &edge.spec)
                    .map_err(|e| Error::new("EFETCH", e))
            },
            extract,
        )
        .map_err(|e| e.to_string())?;
    if !preflight && !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        super::ci::warn_peer_overrides(&ideal);
    }
    let mut options = super::ci::options(cfg, false);
    if preflight && let Some(policy) = &mut options.dependency_engines {
        policy.warn = None;
    }
    // A preview skips reification, including its transitive engine checks.
    // For real installs leave warnings to reify so each is printed once.
    if dry {
        ideal.inert(options).map_err(|e| e.to_string())?;
        // npm/cli install.js and update.js call strictAllowScriptsPreflight
        // before reify, including global previews. Engine warnings were
        // already emitted by inert above.
        if link_project.is_none() && options.strict_allow_scripts && !options.ignore_scripts {
            ideal
                .preflight_scripts(&arb, options)
                .map_err(|e| e.to_string())?;
        }
    } else if (cfg.get("engine-strict") == Some("true") || !matches!(refresh, Refresh::Install(_)))
        && let Some(pkg) = ideal.inventory.get(&format!("node_modules/{name}"))
    {
        super::run_script::engines::check(&pkg.package, cfg, false, false)?;
    }
    if matches!(refresh, Refresh::Standalone) {
        let Some(old) = previous.as_ref() else {
            return Ok((name, false));
        };
        let Some(node) = ideal.inventory.get(&format!("node_modules/{name}")) else {
            return Ok((name, false));
        };
        if (!options.ignore_scripts
            && (!retained::script_free(old, Some(&target))
                || !retained::script_free(&node.package, None)))
            || !retained::standalone(&target, old)
            || node.target.is_some()
            || !node.edges_out.is_empty()
            || !node.package["integrity"].is_string()
            || node.package["version"] != old["version"]
            || !retained::no_runtime_entries(&node.package)
        {
            return Ok((name, false));
        }
    }
    // A complete named graph can retain every dependency. With scripts
    // enabled, allow only a script-free parent and no child replacements.
    let parent_only = matches!(refresh, Refresh::NamedComplete) && !options.ignore_scripts;
    let mut replacements = Vec::new();
    let mut refresh_parent = false;
    let mut preserve = None;
    let mut checked_leaves = None;
    let mut script_free_replacement = false;
    let mut staged_additions = retained::Leaves::new();
    let mut plain_addition = false;
    let mut dangling_children = std::collections::BTreeSet::new();
    let refresh_nested = matches!(
        refresh,
        Refresh::All | Refresh::Named(_) | Refresh::NamedComplete
    );
    if refresh_nested {
        let actual = Arborist::new_global(base, &[])
            .and_then(|global| global.load_global_actual(|candidate| candidate == name))
            .map_err(|e| e.to_string())?;
        let top = format!("node_modules/{name}");
        let prefix = format!("{top}/node_modules/");
        let mut placement = retained::Placement::new();
        let named_complete = matches!(refresh, Refresh::NamedComplete);
        // The legacy update-all comparison accepts independent leaves.
        // Shared or scoped siblings and missing or invalid requests
        // require graph checks even when scripts have been disabled.
        // Otherwise the parent can be replaced without reporting
        // same-version siblings that the swap also refreshes.
        let ignored_invalid_request = options.ignore_scripts
            && matches!(&refresh, Refresh::Named(repairs) if repairs.iter().any(|(from, key)| {
                let direct_owner = from.strip_prefix(&prefix)
                    .is_some_and(|owner| retained::direct_slot(owner, true));
                let unavailable = actual.inventory.get(&format!("{prefix}{key}")).is_some_and(|node|
                    matches!(node.errors.as_slice(), [error] if error.code == "ENOENT"));
                ((from == &top && (key.starts_with('@') || unavailable)) || direct_owner)
                    && actual.inventory.get(from)
                        .and_then(|node| node.edges_out.get(key))
                        .is_some_and(|edge| actual.edge_error(edge) == Some("INVALID"))
            }));
        let has_private = || {
            actual.inventory.iter().any(|(path, _)| {
                path.strip_prefix(&prefix)
                    .is_some_and(|child| child.contains("/node_modules/"))
            })
        };
        let invalid_direct = matches!(&refresh, Refresh::Named(repairs)
        if repairs.len() == 1 && repairs.iter().all(|(from, key)| {
            from == &top && actual.inventory.get(from)
                .and_then(|node| node.edges_out.get(key))
                .is_some_and(|edge| actual.edge_error(edge) == Some("INVALID"))
        }));
        let named_private = (named_complete || invalid_direct) && has_private();
        let plain_parent = (!options.ignore_scripts
            || named_private
            || ignored_invalid_request
            || (matches!(refresh, Refresh::All)
                && actual.inventory.iter().any(|(location, node)| {
                    location
                        .strip_prefix(&prefix)
                        .is_some_and(|child| child.starts_with('@') || !node.edges_out.is_empty())
                        || (location == top
                            && node.edges_out.values().any(|edge| {
                                edge.prod()
                                    && (edge.to.is_none()
                                        || actual.edge_error(edge) == Some("INVALID"))
                            }))
                })))
            && name != "npm"
            && previous
                .as_ref()
                .is_some_and(|pkg| retained::script_free_parent(pkg, &target))
            && ideal.inventory.get(&top).is_some_and(|node| {
                node.package["man"].is_null() && retained::script_free(&node.package, None)
            });
        let missing_modules = plain_parent
            && target
                .join("node_modules")
                .symlink_metadata()
                .is_err_and(|err| err.kind() == io::ErrorKind::NotFound);
        let mut addition_count = match &refresh {
            Refresh::Named(repairs) if plain_parent => {
                retained::script_free_additions(&prefix, &actual, &ideal, repairs)
            }
            // With no installed siblings, update-all and a named update
            // have identical missing production requests. A dangling link
            // or an untracked directory must not qualify as absent.
            Refresh::All if missing_modules && !options.ignore_scripts => {
                actual.inventory.get(&top).and_then(|owner| {
                    let requests = owner
                        .edges_out
                        .keys()
                        .map(|key| (top.clone(), key.clone()))
                        .collect();
                    retained::script_free_additions(&prefix, &actual, &ideal, &requests)
                })
            }
            _ => None,
        };
        plain_addition = addition_count.is_some();
        // npm's global update-all starts from a fresh ideal tree. diff.js
        // considers an installed package without integrity changed when
        // the newly resolved node has integrity, even at the same version.
        // An update can also fetch a complete branch when none of
        // its dependencies are installed. A file or dangling symlink is
        // not an empty modules directory. Reuse validated siblings only
        // for a named repair with a missing production request.
        if let Refresh::Named(repairs) = &refresh
            && !missing_modules
            && (options.ignore_scripts || plain_addition)
            && name != "npm"
            && repairs.iter().any(|(from, key)| {
                let hoisted = from
                    .strip_prefix(&prefix)
                    .is_some_and(|child| retained::direct_slot(child, true))
                    && ideal
                        .inventory
                        .get(from)
                        .and_then(|owner| owner.edges_out.get(key))
                        .and_then(|edge| edge.to.as_deref())
                        .and_then(|path| path.strip_prefix(&prefix))
                        == Some(key.as_str());
                (from == &top || hoisted)
                    && actual
                        .inventory
                        .get(from)
                        .and_then(|node| node.edges_out.get(key))
                        .is_some_and(|edge| actual.edge_error(edge) == Some("MISSING"))
            })
            && let Some((leaves, order)) = retained::plan(&target, &prefix, &actual, &ideal)
        {
            preserve = Some(leaves);
            placement = order;
        }
        if preserve.is_none()
            && options.ignore_scripts
            && name != "npm"
            && let Refresh::Named(repairs) = &refresh
            && !repairs.is_empty()
            && let Some((leaves, order)) =
                retained::plan_conflict(&target, &top, &actual, &ideal, repairs)
        {
            preserve = Some(leaves);
            placement = order;
        }
        if preserve.is_none()
            && plain_parent
            && !options.ignore_scripts
            && !plain_addition
            && let Refresh::Named(repairs) = &refresh
            && let Some((leaves, replaces_direct)) =
                retained::script_free_conflict(&target, &top, &actual, &ideal, repairs)
        {
            preserve = Some(leaves);
            if replaces_direct {
                script_free_replacement = true;
            } else {
                plain_addition = true;
                addition_count = Some(repairs.len());
            }
        }
        if parent_only && !plain_parent {
            return Ok((name, false));
        }
        if plain_parent && matches!(refresh, Refresh::All) {
            checked_leaves = retained::script_free_leaves(&target, &top, &actual, &ideal);
            if checked_leaves.is_none()
                && !plain_addition
                && let Some((installed, added, order)) =
                    retained::partial_script_free(&target, &top, &actual, &ideal)
            {
                checked_leaves = Some(installed);
                staged_additions = added;
                placement = order;
            }
            script_free_replacement = checked_leaves.is_some();
        }
        if plain_parent
            && !script_free_replacement
            && !plain_addition
            && preserve.is_none()
            && matches!(refresh, Refresh::Named(_) | Refresh::All)
            && let Some((leaves, added, order)) =
                retained::invalid_script_free_leaves(&target, &top, &actual, &ideal)
        {
            script_free_replacement = true;
            // Only the exact physical links validated for replacement
            // can have missing versions or ENOENT load errors.
            for (child, leaf) in &leaves {
                if leaf.dangling() {
                    dangling_children.insert(child.clone());
                }
            }
            staged_additions = added;
            placement = order;
            if matches!(refresh, Refresh::All) {
                checked_leaves = Some(leaves);
            } else {
                preserve = Some(leaves);
            }
        }
        if plain_parent
            && !script_free_replacement
            && preserve.is_none()
            && !plain_addition
            && (named_private || (matches!(refresh, Refresh::All) && has_private()))
            && let Some(leaves) = retained::complete_private(&target, &top, &actual, &ideal)
        {
            script_free_replacement = true;
            if named_private {
                preserve = Some(leaves);
            } else {
                checked_leaves = Some(leaves);
            }
        }
        let private_replacements = checked_leaves
            .as_ref()
            .map_or(0, retained::private_replacements);
        let fresh_branch = (preserve.is_some()
            || private_replacements > 0
            || !staged_additions.is_empty()
            || target
                .join("node_modules")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
            && previous.as_ref().is_some_and(|old| {
                ideal.inventory.get(&top).is_some_and(|next| {
                    old["version"] == next.package["version"]
                        && old["dependencies"] == next.package["dependencies"]
                })
            });
        refresh_parent = (matches!(refresh, Refresh::All) || named_complete || fresh_branch || script_free_replacement)
            && (options.ignore_scripts || parent_only || script_free_replacement || plain_addition)
            && previous
                .as_ref()
                .is_some_and(|pkg| pkg["_integrity"].is_null() && pkg["bin"].is_null())
            && ideal.inventory.get(&top).is_some_and(|node| {
                node.package["integrity"].is_string() && node.package["bin"].is_null()
            })
            // Determine completeness before walking changes. A parent and
            // its nested leaf may both change in one staged replacement.
            && ideal.inventory.iter().all(|(path, node)| {
                !path.starts_with(&prefix)
                    || (node.target.is_none()
                        && node.errors.is_empty()
                        && (!parent_only || (node.package["bin"].is_null() && !node.has_install_script()))
                        && (fresh_branch || actual.inventory.get(path).is_some()))
            })
            && actual.inventory.iter().all(|(path, node)| {
                !path.starts_with(&prefix)
                    || (node.target.is_none()
                        && (node.errors.is_empty() || path.strip_prefix(&prefix).is_some_and(|key| dangling_children.contains(key)))
                        && ideal
                            .inventory
                            .get(path)
                            .is_some_and(|next| next.package["name"] == node.package["name"]))
            });
        // Determine which executables are fully owned before comparing
        // versions. An incomplete command cannot authorize a different
        // replacement version for a satisfying package.
        if (script_free_replacement || named_complete) && !refresh_parent {
            return Ok((name, false));
        }
        if named_complete && preserve.is_none() {
            preserve = retained::reachable_siblings(&target, &top, &actual, !options.no_bin_links);
            if preserve.is_none() {
                return Ok((name, false));
            }
        }
        // Update-all compares every source, including already linked
        // executables. Accept a populated .bin only after establishing
        // ownership of all entries. Recheck them before publication.
        if refresh_parent
            && !script_free_replacement
            && matches!(refresh, Refresh::All)
            && target
                .join("node_modules")
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir())
            && !target
                .join("node_modules/.bin")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            checked_leaves =
                retained::complete_siblings(&target, &top, &actual, !options.no_bin_links);
        }
        // --no-bin-links controls link creation, not source comparison.
        // A fresh global update can replace leaves at the same version.
        let compare_sources = script_free_replacement
            || (refresh_parent
                && (named_complete || matches!(refresh, Refresh::All))
                && retained::complete_leaves(
                    &target,
                    &top,
                    &actual,
                    &ideal,
                    preserve.as_mut(),
                    checked_leaves.is_some(),
                ));
        if !compare_sources {
            if named_complete {
                return Ok((name, false));
            }
            // Different versions or layout changes use the existing
            // version diff, without enabling same-version replacements.
            checked_leaves = None;
        }
        // A nested request may have moved due to hoisting. Compare its
        // source and specification before following the new destination.
        if let Refresh::Named(repairs) = &mut refresh {
            repairs.retain(|(from, key)| {
                let Some(parent) = actual.inventory.get(from) else {
                    return false;
                };
                let Some(next) = ideal.inventory.get(from) else {
                    return false;
                };
                let old = parent.edges_out.get(key);
                let new = next.edges_out.get(key);
                parent.version == next.version
                    && old.zip(new).is_some_and(|(a, b)| a.spec == b.spec)
            });
        }
        for (location, node) in ideal.inventory.iter() {
            let Some(child) = location.strip_prefix(&prefix) else {
                continue;
            };
            if refresh_parent
                && preserve
                    .as_ref()
                    .is_some_and(|leaves| retained::contains(leaves, child))
            {
                continue;
            }
            if !refresh_parent
                && let Refresh::Named(repairs) = &refresh
                && (!node.edges_out.is_empty()
                    || !node.edges_in.iter().any(|edge| repairs.contains(edge)))
            {
                continue;
            }
            let installed = actual.inventory.get(location);
            if installed.is_some_and(|old| old.version == node.version) {
                let replacing = preserve
                    .as_ref()
                    .and_then(|leaves| leaves.get(child))
                    .is_some_and(retained::Leaf::replacing);
                if !compare_sources && !replacing {
                    continue;
                }
                if !modpkg_arborist::FilteredDiff::changes_at(&actual, &ideal, location, base)
                    .map_err(|e| e.to_string())?
                {
                    if replacing {
                        // Never discard an unchanged installed source.
                        return Ok((name, false));
                    }
                    continue;
                }
            }
            let mut parts = child.split("/node_modules/").peekable();
            let mut ancestor = format!("node_modules/{name}");
            let leaf = loop {
                let part = parts.next().ok_or("Invalid global location")?;
                super::link::check(part)?;
                if parts.peek().is_none() {
                    break part;
                }
                ancestor.push_str("/node_modules/");
                ancestor.push_str(part);
                if fresh_branch && refresh_parent {
                    if ideal
                        .inventory
                        .get(&ancestor)
                        .is_none_or(|node| node.package["name"] != part)
                    {
                        return Ok((name, false));
                    }
                    continue;
                }
                let Some(parent) = actual.inventory.get(&ancestor) else {
                    return Ok((name, false));
                };
                if parent.target.is_some()
                    || !parent.errors.is_empty()
                    || parent.package["name"] != part
                    || parent.version.is_none()
                    || ideal.inventory.get(&ancestor).is_none_or(|wanted| {
                        (!refresh_parent && wanted.version != parent.version)
                            || wanted.package["name"] != part
                    })
                {
                    return Ok((name, false));
                }
            };
            // In a complete replacement the staged subtree includes its
            // own .bin directories. A leaf-only move would leave them behind.
            if node.package["name"] != leaf
                || (!refresh_parent && !node.package["bin"].is_null())
                || installed.is_some_and(|old| {
                    old.target.is_some()
                        || (!old.errors.is_empty() && !dangling_children.contains(child))
                        || old.package["name"] != leaf
                        || (!refresh_parent && !old.package["bin"].is_null())
                })
            {
                return Ok((name, false));
            }
            replacements.push(LeafUpdate {
                path: child.to_owned(),
                name: leaf.to_owned(),
                previous: installed.and_then(|old| old.version.clone()),
                wanted: node
                    .version
                    .clone()
                    .ok_or("Missing global dependency version")?,
            });
        }
        if fresh_branch
            && refresh_parent
            && preserve.is_none()
            && placement.is_empty()
            && replacements.len() > 1
            && let Some(order) = retained::fresh_placement(&prefix, &actual, &ideal)
        {
            placement = order;
        }
        if (fresh_branch || compare_sources) && refresh_parent {
            // treeverse.depth visits each parent before its descendants,
            // with siblings popped from the end of the children list.
            replacements.sort_by(|a, b| {
                if !placement.is_empty() {
                    let rank = |path: &str| placement.get(path.split("/node_modules/").next()?);
                    let order = rank(&b.path).cmp(&rank(&a.path));
                    if !order.is_eq() {
                        return order;
                    }
                }
                a.path
                    .split("/node_modules/")
                    .map(std::cmp::Reverse)
                    .cmp(b.path.split("/node_modules/").map(std::cmp::Reverse))
            });
        }
        if checked_leaves.as_ref().is_some_and(|leaves| {
            leaves.len() + staged_additions.len() + private_replacements != replacements.len()
        }) {
            // A whole-tree swap must not discard unselected siblings.
            return Ok((name, false));
        }
        if let Some(expected) = addition_count
            && refresh_parent
            && (replacements.len() != expected
                || (placement.len() != expected
                    && preserve
                        .as_ref()
                        .is_none_or(|leaves| retained::private_additions(leaves) != expected)
                    && (expected > 1
                        || (preserve.is_some()
                            && replacements.iter().any(|leaf| leaf.name.contains('/')))))
                || replacements.iter().any(|leaf| leaf.previous.is_some()))
        {
            return Ok((name, false));
        }
        if (replacements.is_empty() && !named_complete) || (parent_only && !replacements.is_empty())
        {
            return Ok((name, false));
        }
    }
    if let Some(report) = report.as_deref_mut() {
        if dry {
            report.tree_funding(&ideal);
        }
        // Events are displayed in reverse order by reify-output.
        let top = format!("node_modules/{name}");
        if refresh_nested {
            for child in replacements.iter().rev() {
                let path = target.join("node_modules").join(&child.path);
                if dangling_children.contains(&child.path) {
                    report.change(&path, &child.name, None, Some(&child.wanted));
                    continue;
                }
                report.record(
                    &path,
                    &child.name,
                    child.previous.as_deref(),
                    Some(&child.wanted),
                );
            }
        } else if matches!(refresh, Refresh::Upgrade(_)) {
            use crate::utils::reify_output::diff::Package;
            let actual = Arborist::new_global(base, &[])
                .and_then(|global| global.load_global_actual(|candidate| candidate == name))
                .map_err(|e| e.to_string())?;
            let prefix = format!("{top}/node_modules/");
            let paths = actual
                .inventory
                .iter()
                .chain(ideal.inventory.iter())
                .map(|(path, _)| path)
                .filter(|path| path.starts_with(&prefix))
                .collect::<std::collections::BTreeSet<_>>();
            for path in paths.into_iter().rev() {
                let old = actual.inventory.get(path);
                if let Some(next) = ideal.inventory.get(path) {
                    let version = old.and_then(|node| node.version.as_deref());
                    if old.is_none() || version != next.version.as_deref() {
                        report.record(
                            &base.join(path),
                            &next.name,
                            version,
                            next.version.as_deref(),
                        );
                    }
                } else if let Some(old) = old {
                    report.details.remove(Package {
                        name: &old.name,
                        version: old.version.as_deref(),
                        path: &report::native_path(&base.join(path)),
                    });
                    report.removal(1);
                }
            }
        } else if previous.is_none() {
            let prefix = format!("{top}/node_modules/");
            let mut nested: Vec<_> = ideal
                .inventory
                .iter()
                .filter(|(path, _)| path.starts_with(&prefix))
                .collect();
            nested.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
            for (path, node) in nested {
                report.record(&base.join(path), &node.name, None, node.version.as_deref());
            }
        }
        if (!refresh_nested || refresh_parent)
            && let Some(node) = ideal.inventory.get(&top)
        {
            let old = previous.as_ref().and_then(|pkg| pkg["version"].as_str());
            report.record(&target, &name, old, node.version.as_deref());
        }
    }
    if dry {
        arb.validate_ideal(&ideal, options)
            .map_err(|e| e.to_string())?;
        if let Some(output) = report {
            let entries = arb
                .preview_script_details(&ideal, options, false)
                .map_err(|e| e.to_string())?;
            output.scripts(base, entries);
        }
        return Ok((name, previous.is_some()));
    }
    // npm/cli install.js and update.js pass flatOptions to Arborist.
    // Lifecycle config describes the invocation, not the staging project.
    let arb = if !options.ignore_scripts && link_project.is_none() {
        let command = match &refresh {
            Refresh::Install(command) => *command,
            _ => "update",
        };
        let explicit = cfg.source("prefix") == Some(Source::Cli) && !cfg.interpolated("prefix");
        let local = if explicit {
            PathBuf::from(cfg.get("prefix").ok_or("Missing prefix")?)
        } else {
            std::env::current_dir().map_err(io_error)?
        };
        let custom = cfg
            .source("user-agent")
            .is_some_and(|s| s != Source::Default);
        let env = if custom {
            super::script_env::script_env_for_selection(cfg, &local, command, false)
        } else {
            super::script_env::script_env(cfg, &local, command)
        };
        let arb = arb.with_script_options(
            env,
            cfg.script_shell().map(Into::into),
            cfg.get("foreground-scripts") == Some("true"),
        );
        if !custom && cfg.launcher_node().is_none() {
            arb.with_script_user_agent(super::script_env::native_user_agent::<false>)
        } else {
            arb
        }
    } else {
        arb
    };
    if !refresh_nested
        && !options.no_bin_links
        && let Some(pkg) = ideal.inventory.get(&format!("node_modules/{name}"))
    {
        check_global_bins(&target, &pkg.package, previous.as_ref())?;
    }
    // The staging tree also contains the current parent and unchanged
    // siblings. Only the replacements may run lifecycle hooks.
    // Rebuild only authorizes scripts with matching source metadata. Keep
    // the resolver's pins in the disposable project, never in the prefix.
    let review_lock = (refresh_nested && !options.ignore_scripts && !refresh_parent)
        .then(|| ideal.lockfile_v3())
        .transpose()
        .map_err(|e| e.to_string())?;
    let mut staging = options;
    // A same-version standalone refresh never executes a hook based
    // on abbreviated metadata. Check the actual archive before swapping.
    staging.ignore_scripts |= refresh_nested || matches!(refresh, Refresh::Standalone);
    let (mut tree, _) = arb
        .reify_parallel(
            Some(ideal),
            staging,
            if cfg.offline() { 1 } else { 8 },
            extract,
        )
        .map_err(|e| e.to_string())?;
    if let Some(report) = report.as_deref_mut() {
        report.tree_funding(&tree);
    }
    if let Some(lock) = review_lock {
        fs::write(dir.join("package-lock.json"), lock.to_string()).map_err(io_error)?;
        let prefix = format!("node_modules/{name}/node_modules/");
        let parent = dir.join("node_modules").join(&name);
        for leaf in &replacements {
            let staged = leaf.destination(&parent)?;
            if !verify_leaf(&staged, &leaf.name, &leaf.wanted)? {
                return Ok((name, false));
            }
        }
        let report = arb
            .rebuild_filtered(options, |node, bundled| {
                !bundled
                    && node
                        .location
                        .strip_prefix(&prefix)
                        .is_some_and(|path| replacements.iter().any(|leaf| leaf.path == path))
            })
            .map_err(|e| e.to_string())?;
        tree.unreviewed_scripts = report.unreviewed_scripts;
    }
    if let Some(output) = report {
        output.scripts(base, std::mem::take(&mut tree.unreviewed_scripts));
    } else if !matches!(cfg.get("loglevel"), Some("silent" | "error"))
        && cfg.get("json") != Some("true")
        && let Some(message) = crate::utils::reify_output::warning(&tree.unreviewed_scripts, true)
    {
        eprintln!("mod warn install-scripts {message}");
    }
    let source = dir.join("node_modules").join(&name);
    let manifest = PackageJson::load(&source)?.content;
    if alias.is_some() && manifest["name"] != expected_name {
        return Err("EMANIFESTMISMATCH".into());
    }
    if let Some(old) = previous {
        if refresh_nested {
            if manifest["name"] != name || manifest["version"] != old["version"] {
                return Err("EMANIFESTMISMATCH".into());
            }
            if refresh_parent && (!options.ignore_scripts || script_free_replacement) {
                let installed = plain_manifest(
                    &target,
                    &name,
                    old["version"].as_str().ok_or("EMANIFESTMISMATCH")?,
                )?;
                if !retained::script_free_parent(&manifest, &source)
                    || !retained::script_free_parent(&installed, &target)
                    || manifest["dependencies"] != old["dependencies"]
                    || installed["dependencies"] != old["dependencies"]
                {
                    return Err("EMANIFESTMISMATCH".into());
                }
            }
            if refresh_parent && plain_addition {
                for leaf in &replacements {
                    let dir = leaf.destination(&source)?;
                    let path = format!("node_modules/{name}/node_modules/{}", leaf.path);
                    let planned = tree.inventory.get(&path).ok_or("EMANIFESTMISMATCH")?;
                    if !leaf_manifest(&dir, &leaf.name, &leaf.wanted)?
                        .is_some_and(|pkg| retained::script_free_archive(&pkg, &dir, planned))
                    {
                        return Err("EMANIFESTMISMATCH: unexpected global addition".into());
                    }
                }
                if preserve.is_none()
                    && !target
                        .join("node_modules")
                        .symlink_metadata()
                        .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
                {
                    return Err("EEXIST: global subtree changed".into());
                }
            }
            if refresh_parent && manifest["bin"].is_null() {
                if let Some(leaves) = &preserve {
                    if script_free_replacement
                        && (!retained::script_free_files(&target, leaves)?
                            || !retained::script_free_staged_files(
                                &source,
                                leaves,
                                &staged_additions,
                            )?)
                    {
                        return Err("EMANIFESTMISMATCH: unexpected global leaf".into());
                    }
                    retained::publish(base, &target, &source, leaves)?;
                } else {
                    if let Some(leaves) = checked_leaves {
                        retained::validate_publication(&target, &source, &leaves)?;
                        if script_free_replacement {
                            if !retained::script_free_files(&target, &leaves)? {
                                return Err(
                                    "EMANIFESTMISMATCH: unexpected installed global leaf".into()
                                );
                            }
                            if !retained::script_free_staged_files(
                                &source,
                                &leaves,
                                &staged_additions,
                            )? {
                                return Err("EMANIFESTMISMATCH: unexpected global leaf".into());
                            }
                        }
                    }
                    replace_installation(base, &target, &source, &old, &manifest, false)?;
                }
                return Ok((name, true));
            }
            let changed = refresh_children(base, &source, &target, &replacements)?;
            return Ok((name, changed));
        }
        if versionless {
            if identical_payload(&source, &target).unwrap_or(false) {
                return Ok((name, false));
            }
            return Err(format!("EEXIST: {}", target.display()));
        }
        if manifest["name"] != expected_name {
            return Err("EMANIFESTMISMATCH".into());
        }
        if matches!(refresh, Refresh::Standalone) {
            let installed = plain_manifest(
                &target,
                &name,
                old["version"].as_str().ok_or("EMANIFESTMISMATCH")?,
            )?;
            if manifest["version"] != old["version"]
                || !retained::standalone(&source, &manifest)
                || !retained::standalone(&target, &installed)
                || (!options.ignore_scripts
                    && (!retained::script_free(&manifest, Some(&source))
                        || !retained::script_free(&installed, Some(&target))))
            {
                return Err("EMANIFESTMISMATCH".into());
            }
        }
        if let Refresh::Upgrade(expected) = refresh {
            let value = manifest["version"].as_str().unwrap_or_default();
            if modpkg_node_semver::SemVer::parse(value).ok() != Some(expected) {
                return Err("EMANIFESTMISMATCH".into());
            }
        }
        replace_installation(
            base,
            &target,
            &source,
            &old,
            &manifest,
            !options.no_bin_links,
        )?;
        return Ok((name, true));
    }
    if !options.no_bin_links {
        if bin_target(&target, true).map_err(io_error)?.is_symlink() {
            return Err("EINVALIDLOCATION: global bin symlink".into());
        }
        for bin in get_paths(&target, &manifest, true, true).map_err(io_error)? {
            if bin.symlink_metadata().is_ok() {
                return Err(format!("EEXIST: {}", bin.display()));
            }
        }
    }
    super::link::directory(&modules)?;
    super::link::directory(parent)?;
    fs::rename(&source, &target).map_err(io_error)?;
    if !options.no_bin_links
        && let Err(e) = BinLinks::default().link(&target, &manifest, true, true, false)
    {
        fs::rename(&target, &source).map_err(io_error)?;
        return Err(e.to_string());
    }
    Ok((name, false))
}
fn plan_removal(
    base: &Path,
    name: &str,
    local: Option<&Path>,
    paths: &mut Vec<PathBuf>,
    dangling: &mut Vec<(usize, PathBuf)>,
    details: &mut crate::utils::reify_output::diff::Details,
) -> Result<usize, String> {
    use crate::utils::reify_output::diff::Package;
    super::link::check(name)?;
    let modules = base.join("node_modules");
    let path = modules.join(name);
    if modules.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
        return Err("EINVALIDLOCATION: unexpected symlink".into());
    }
    // A no-argument uninstall may unlink this project, never an unrelated target.
    // With an explicit name the link itself is the requested entry.
    // Keep its lexical path for bin ownership checks and retirement.
    if let Some(project) = local
        && path.is_symlink()
    {
        let expected = fs::canonicalize(project).map_err(io_error)?;
        if fs::canonicalize(&path).map_err(io_error)? != expected {
            return Err("EINVALIDLOCATION: unrelated global link".into());
        }
    }
    if !path.try_exists().map_err(io_error)? {
        // A broken explicit link still belongs to the actual tree. Its
        // version and bins are unknown; retire only the named link.
        if local.is_none() && path.is_symlink() {
            dangling.push((paths.len(), fs::read_link(&path).map_err(io_error)?));
            details.remove(Package {
                name,
                version: None,
                path: &report::native_path(&path),
            });
            paths.push(path);
            return Ok(1);
        }
        return Ok(0);
    }
    let mut package = PackageJson::load(&path)?;
    if path.is_symlink() {
        // Match placement while checking ownership against the installed
        // link itself. Never remove a command claimed by another package.
        super::link::expand_directory_bins(&mut package)?;
    }
    let pkg = package.content;
    if pkg["name"] != name {
        return Err("Package name mismatch".into());
    }
    paths.extend(modpkg_bin_links::owned_paths(&path, &pkg).map_err(io_error)?);
    let mut count = 1;
    // Removing a workspace link never removes the linked project's tree.
    if !path.is_symlink() && path.join("node_modules").is_dir() {
        let tree = Arborist::new_global(base, &[])
            .and_then(|arb| arb.load_global_actual(|candidate| candidate == name))
            .map_err(|e| e.to_string())?;
        let prefix = format!("node_modules/{name}/node_modules/");
        // Details reverses events for output. Queue descendants before
        // their ancestors so the public report walks the branch top down.
        let mut nested: Vec<_> = tree
            .inventory
            .iter()
            .filter(|(location, _)| location.starts_with(&prefix))
            .collect();
        nested.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
        for (location, node) in nested {
            details.remove(Package {
                name: &node.name,
                version: node.version.as_deref(),
                path: &report::native_path(&base.join(location)),
            });
            count += 1;
        }
    }
    details.remove(Package {
        name,
        version: pkg["version"].as_str(),
        path: &report::native_path(&path),
    });
    paths.push(path);
    Ok(count)
}

fn replace(
    base: &Path,
    paths: &[PathBuf],
    place: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let retired = tempfile::tempdir_in(base).map_err(io_error)?;
    let mut moved = 0;
    let result = paths
        .iter()
        .enumerate()
        .try_for_each(|(i, source)| {
            fs::rename(source, retired.path().join(i.to_string())).map_err(io_error)?;
            moved += 1;
            Ok(())
        })
        .and_then(|()| place(retired.path()));
    if let Err(err) = result {
        for j in (0..moved).rev() {
            if paths[j].symlink_metadata().is_ok()
                || fs::rename(retired.path().join(j.to_string()), &paths[j]).is_err()
            {
                return Err(format!(
                    "{err}. Rollback failed. Recover files from {}",
                    retired.keep().display()
                ));
            }
        }
        return Err(err);
    }
    retired.close().map_err(io_error)
}

struct LeafUpdate {
    path: String,
    name: String,
    previous: Option<String>,
    wanted: String,
}

impl LeafUpdate {
    // Recheck each physical parent after staging hooks have run. A scope,
    // package or node_modules symlink must never redirect a retirement.
    fn destination(&self, parent: &Path) -> Result<PathBuf, String> {
        let mut path = parent.to_owned();
        for part in std::iter::once("node_modules").chain(self.path.split('/')) {
            match path.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound && path != parent => {}
                Err(err) => return Err(io_error(err)),
                _ => return Err("EINVALIDLOCATION: unexpected global subtree".into()),
            }
            path.push(part);
        }
        Ok(path)
    }
}

// Reject symlinks and verify the manifest at publication time. Do not
// overwrite an unrecognized entry that appeared after the graph scan.
fn verify_leaf(path: &Path, name: &str, version: &str) -> Result<bool, String> {
    Ok(leaf_manifest(path, name, version)?.is_some())
}

fn plain_manifest(path: &Path, name: &str, version: &str) -> Result<serde_json::Value, String> {
    checked_manifest(path, name, version, &serde_json::Value::Null)
}

fn checked_manifest(
    path: &Path,
    name: &str,
    version: &str,
    bin: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if !path.symlink_metadata().map_err(io_error)?.is_dir()
        || !path
            .join("package.json")
            .symlink_metadata()
            .map_err(io_error)?
            .is_file()
    {
        return Err("EINVALIDLOCATION: unexpected global subtree".into());
    }
    let pkg = PackageJson::load(path)?.content;
    if pkg["name"] != name || pkg["version"] != version || &pkg["bin"] != bin {
        return Err("EMANIFESTMISMATCH".into());
    }
    Ok(pkg)
}

fn leaf_manifest(
    path: &Path,
    name: &str,
    version: &str,
) -> Result<Option<serde_json::Value>, String> {
    let pkg = plain_manifest(path, name, version)?;
    match path.join("node_modules").symlink_metadata() {
        Ok(_) => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Some(pkg)),
        Err(e) => Err(io_error(e)),
    }
}

fn refresh_children(
    base: &Path,
    source: &Path,
    target: &Path,
    children: &[LeafUpdate],
) -> Result<bool, String> {
    let mut retired = Vec::new();
    let mut paths = Vec::new();
    for child in children {
        let staged = child.destination(source)?;
        let destination = child.destination(target)?;
        if !verify_leaf(&staged, &child.name, &child.wanted)? {
            return Ok(false);
        }
        if let Some(previous) = &child.previous {
            if !verify_leaf(&destination, &child.name, previous)? {
                return Ok(false);
            }
            retired.push(destination.clone());
        } else {
            match destination.symlink_metadata() {
                Ok(_) => return Err(format!("EEXIST: {}", destination.display())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(io_error(e)),
            }
        }
        let depth = if child.name.starts_with('@') { 2 } else { 1 };
        let modules = destination.ancestors().nth(depth);
        let modules = modules.ok_or("Invalid global location")?.to_owned();
        paths.push((staged, destination, modules));
    }
    let mut created = Vec::new();
    let result = replace(base, &retired, |_| {
        for (i, (from, to, modules)) in paths.iter().enumerate() {
            let mut place = || {
                for dir in [modules.as_path(), to.parent().unwrap()] {
                    if !dir.try_exists()? {
                        fs::create_dir(dir)?;
                        created.push(dir.to_owned());
                    }
                }
                fs::rename(from, to)
            };
            if let Err(err) = place() {
                for (src, dest, _) in paths[..i].iter().rev() {
                    fs::rename(dest, src).map_err(io_error)?;
                }
                return Err(io_error(err));
            }
        }
        Ok(())
    });
    if result.is_err() {
        for dir in created.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
    result.map(|()| true)
}

// Accept an absolute direct entry, or a relative spelling with dot
// components and at most one parent step. Never collapse a directory
// followed by ".." since that directory might itself be a link.
#[cfg(unix)]
fn dangling_destination(dir: &Path, raw: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let file = raw.file_name()?;
    if raw.is_absolute() {
        return (dir.join(file).as_os_str() == raw.as_os_str()
            || dir
                .parent()
                .is_some_and(|parent| parent.join(file).as_os_str() == raw.as_os_str()))
        .then(|| raw.to_owned());
    }
    // A trailing slash or "/." requires a directory, not a file.
    if !raw.to_str()?.ends_with(file.to_str()?) {
        return None;
    }
    let mut base = dir;
    for part in raw.parent()?.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if base == dir => base = dir.parent()?,
            _ => return None,
        }
    }
    Some(base.join(file))
}

// npm reports a versionless change for a dangling package link. Never
// read a linked manifest. Require an absent direct destination before
// changing the original spelling.
fn report_dangling_link(
    path: &Path,
    name: &str,
    report: &mut Report,
    dry: bool,
) -> Result<(), String> {
    if cfg!(unix)
        && let Some(dir) = path.parent()
        && let Ok(raw) = fs::read_link(path)
        && let Ok(normalized) = modpkg_npm_package_arg::node_relative(dir, &dir.join(&raw))
    {
        if raw.is_relative() && normalized.as_os_str() == raw.as_os_str() {
            if matches!(path.try_exists(), Ok(false)) {
                report.repair(path, name, None);
            }
            return Ok(());
        }
        #[cfg(unix)]
        if let Some(destination) = dangling_destination(dir, &raw)
            && dir
                .canonicalize()
                .is_ok_and(|real| real.as_os_str() == dir.as_os_str())
            && destination
                .symlink_metadata()
                .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
        {
            if !dry {
                replace(dir, &[path.to_owned()], |retired| {
                    if fs::read_link(retired.join("0"))
                        .map_err(io_error)?
                        .as_os_str()
                        != raw.as_os_str()
                        || !destination
                            .symlink_metadata()
                            .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
                    {
                        return Err("EINVALIDLOCATION: global link changed during update".into());
                    }
                    std::os::unix::fs::symlink(&normalized, path).map_err(io_error)
                })?;
            }
            report.repair(path, name, None);
        }
    }
    #[cfg(not(unix))]
    let _ = dry;
    Ok(())
}

fn update_one(
    cfg: &Config,
    base: &Path,
    name: &str,
    all: bool,
    report: &mut Report,
) -> Result<bool, String> {
    super::link::check(name)?;
    let modules = base.join("node_modules");
    let target = modules.join(name);
    if modules.is_symlink() || target.parent().is_some_and(Path::is_symlink) {
        return Err("EINVALIDLOCATION: unexpected symlink".into());
    }
    // Never install into a linked project.
    match target.symlink_metadata() {
        Ok(meta) if meta.is_symlink() && !all => {
            report_dangling_link(&target, name, report, cfg.get("dry-run") == Some("true"))?;
            return Ok(false);
        }
        Ok(meta) if meta.is_symlink() => return Err("EINVALIDLOCATION: unexpected symlink".into()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io_error(e)),
    }
    let old = PackageJson::load(&target)?.content;
    if old["name"] != name {
        return Err("Package name mismatch".into());
    }
    let next = modpkg_pacote::registry::manifest(cfg, name, cfg.get("tag").unwrap_or("latest"))?;
    let version = |pkg: &serde_json::Value| {
        modpkg_node_semver::SemVer::parse(pkg["version"].as_str().unwrap_or_default())
            .map_err(|e| e.to_string())
    };
    let wanted = version(&next)?;
    let installed = version(&old)?;
    if wanted == installed
        && next["dependencies"]
            .as_object()
            .is_some_and(|d| !d.is_empty())
    {
        // Named global updates load the actual tree before building the
        // ideal tree. Preserve valid ranges, including older satisfiers.
        let refresh = if all {
            Refresh::All
        } else {
            let tree = Arborist::new_global(base, &[])
                .and_then(|arb| arb.load_global_actual(|candidate| candidate == name))
                .map_err(|e| e.to_string())?;
            let top = format!("node_modules/{name}");
            let mut repairs = std::collections::BTreeSet::new();
            // Queue each location once even in a shared or cyclic graph.
            let mut seen = std::collections::HashSet::from([top.as_str()]);
            let prefix = format!("{top}/node_modules/");
            let mut pending = vec![top.as_str()];
            while let Some(location) = pending.pop() {
                let Some(node) = tree.inventory.get(location) else {
                    continue;
                };
                if node.target.is_some() || !node.errors.is_empty() {
                    continue;
                }
                for edge in node.edges_out.values().filter(|edge| edge.prod()) {
                    match tree.edge_error(edge) {
                        Some("MISSING" | "INVALID") => {
                            repairs.insert((location.to_owned(), edge.name.clone()));
                        }
                        None => {
                            if let Some(to) = edge.to.as_deref()
                                && to.starts_with(&prefix)
                                && seen.insert(to)
                            {
                                pending.push(to);
                            }
                        }
                        _ => {}
                    }
                }
            }
            if repairs.is_empty() {
                let options = super::ci::options(cfg, false);
                if (!options.ignore_scripts
                    && (!retained::script_free_parent(&old, &target)
                        || !retained::script_free(&next, None)))
                    || name == "npm"
                    || !old["_integrity"].is_null()
                    || !old["bin"].is_null()
                    // A valid private request cannot be checked by a
                    // flat sibling walk. Check both complete graphs in
                    // install_tree once the ideal tree is available.
                    || (retained::reachable_siblings(&target, &top, &tree, !options.no_bin_links)
                        .is_none()
                        && !seen.iter().any(|path| {
                            path.strip_prefix(&prefix).is_some_and(|child| child.contains("/node_modules/"))
                        }))
                {
                    return Ok(false);
                }
                Refresh::NamedComplete
            } else {
                Refresh::Named(repairs)
            }
        };
        return install_tree(
            cfg,
            base,
            &format!("{name}@{wanted}"),
            cfg.get("dry-run") == Some("true"),
            None,
            refresh,
            Some(report),
        )
        .map(|(_, changed)| changed);
    }
    let spec = format!("{name}@{wanted}");
    let refresh = if wanted > installed {
        Refresh::Upgrade(wanted)
    } else if wanted == installed
        && name != "npm"
        && (super::ci::options(cfg, false).ignore_scripts
            || (retained::script_free(&old, Some(&target)) && retained::script_free(&next, None)))
        && next["integrity"].is_string()
        && retained::no_runtime_entries(&next)
        && retained::standalone(&target, &old)
    {
        Refresh::Standalone
    } else {
        return Ok(false);
    };
    // Share the staged installation and its ideal inventory with dry runs.
    // The prefix remains untouched until the extracted manifest is verified.
    install_tree(
        cfg,
        base,
        &spec,
        cfg.get("dry-run") == Some("true"),
        None,
        refresh,
        Some(report),
    )
    .map(|(_, changed)| changed)
}

fn replace_installation(
    base: &Path,
    target: &Path,
    source: &Path,
    old: &serde_json::Value,
    manifest: &serde_json::Value,
    bins: bool,
) -> Result<(), String> {
    if old["name"] == "npm" && manifest["name"] == "npm" {
        builtin::preserve(base, target, source).map_err(io_error)?;
    }
    let mut retired = modpkg_bin_links::owned_paths(target, old).map_err(io_error)?;
    if bins {
        for dest in get_paths(target, manifest, true, true).map_err(io_error)? {
            if !retired.contains(&dest) && dest.symlink_metadata().is_ok() {
                return Err(format!("EEXIST: {}", dest.display()));
            }
        }
    }
    retired.push(target.to_owned());
    replace(base, &retired, |_| {
        fs::rename(source, target).map_err(io_error)?;
        if bins && let Err(err) = BinLinks::default().link(target, manifest, true, true, false) {
            for bin in modpkg_bin_links::owned_paths(target, manifest).map_err(io_error)? {
                fs::remove_file(bin).map_err(io_error)?;
            }
            fs::rename(target, source).map_err(io_error)?;
            return Err(io_error(err));
        }
        Ok(())
    })
}

// Discover only direct registry installations. Never follow links into
// workspaces or interpret a nested dependency as a global package.
pub(super) fn installed_names(
    modules: &Path,
    verify_manifest: bool,
) -> Result<Vec<String>, String> {
    scan_installed_names(modules, verify_manifest, None)
}

fn scan_installed_names(
    modules: &Path,
    verify_manifest: bool,
    mut links: Option<&mut Vec<(PathBuf, String)>>,
) -> Result<Vec<String>, String> {
    if modules.is_symlink() {
        return Err("EINVALIDLOCATION: unexpected symlink".into());
    }
    if !modules.try_exists().map_err(io_error)? {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    let mut pending = vec![(modules.to_owned(), String::new())];
    while let Some((dir, scope)) = pending.pop() {
        for entry in fs::read_dir(dir).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let kind = entry.file_type().map_err(io_error)?;
            if !kind.is_dir() {
                if kind.is_symlink()
                    && let Some(output) = links.as_deref_mut()
                    && let Ok(part) = entry.file_name().into_string()
                {
                    let name = format!("{scope}{part}");
                    if super::link::check(&name).is_ok() {
                        output.push((entry.path(), name));
                    }
                }
                continue;
            }
            let Ok(part) = entry.file_name().into_string() else {
                continue;
            };
            if part.starts_with('.') {
                continue;
            }
            if scope.is_empty() && part.starts_with('@') {
                pending.push((entry.path(), format!("{part}/")));
                continue;
            }
            let name = format!("{scope}{part}");
            if !verify_manifest {
                names.push(name);
                continue;
            }
            let manifest = entry.path().join("package.json");
            if !manifest.is_file() || manifest.is_symlink() {
                continue;
            }
            super::link::check(&name)?;
            if PackageJson::load(&entry.path())?.content["name"] == name {
                names.push(name);
            }
        }
    }
    names.sort();
    Ok(names)
}

// npm/cli lib/commands/install.js checks the first explicit npm request
// before Arborist can publish an earlier, otherwise valid package.
fn preflight_npm(cfg: &Config, specs: &[&String]) -> Result<(), String> {
    let Some(spec) = specs
        .iter()
        .find(|s| s.as_str() == "npm" || s.starts_with("npm@"))
    else {
        return Ok(());
    };
    let arg = npa(spec, Path::new(".")).map_err(super::install::argument_error)?;
    // install.js calls pacote.manifest for the first explicit npm request,
    // including local sources and registry aliases. Do not stage a link or
    // extract an archive before the self-update check has succeeded.
    let target = arg.sub_spec.as_deref().unwrap_or(&arg);
    let package = match target.kind {
        Kind::Directory => {
            super::install::check_root_source(cfg, target)?;
            let source = target.fetch_spec.as_deref().ok_or("Missing directory")?;
            super::pkg::load_for_normalize(Path::new(source))?.content
        }
        Kind::File => {
            super::install::check_root_source(cfg, target)?;
            modpkg_pacote::file::global_manifest(Path::new("."), &target.raw_spec)?
        }
        Kind::Tag | Kind::Range | Kind::Version => {
            let request = if spec.as_str() == "npm" {
                cfg.get("tag").unwrap_or("latest")
            } else {
                target.raw_spec.as_str()
            };
            let name = target.name.as_deref().ok_or("Missing package name")?;
            modpkg_pacote::registry::manifest(cfg, name, request)?
        }
        _ => return Ok(()),
    };
    super::run_script::engines::check(&package, cfg, false, true)
}

// npm/cli build-ideal-tree.js #add resolves local manifests before reify
// publishes any request. Recheck at installation instead of retaining all
// archive payloads or trusting that a local source has not changed.
fn preflight_local(
    cfg: &Config,
    base: &Path,
    arg: &PackageSpec,
    check_error: &mut Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    super::install::check_root_source(cfg, arg)?;
    let manifest = match arg.kind {
        Kind::Directory => {
            let source = Path::new(arg.fetch_spec.as_deref().ok_or("Missing directory")?);
            let pkg = super::pkg::load_for_normalize(source)?;
            let modules = base.join("node_modules");
            let bins = cfg.get("bin-links") != Some("false");
            super::link::place_with_status(source, &modules, true, bins, true)?;
            pkg.content
        }
        Kind::File => {
            let pkg = modpkg_pacote::file::global_manifest(Path::new("."), &arg.raw_spec)?;
            super::link::check(pkg["name"].as_str().ok_or("Missing package name")?)?;
            pkg
        }
        Kind::Tag | Kind::Range | Kind::Version | Kind::Alias => return Ok(None),
        _ => return Err("ENOTSUP: expected a registry package or a local tarball".into()),
    };
    // #add must finish before #checkEngineAndPlatform. Keep the first
    // failure while checking the rest of the local manifests. Strict
    // script review also needs this ordering during previews.
    let strict = cfg.get("strict-allow-scripts") == Some("true");
    if check_error.is_none() && (strict || cfg.get("dry-run") != Some("true")) {
        if cfg.get("engine-strict") == Some("true") {
            *check_error = super::run_script::engines::check(&manifest, cfg, false, false).err();
        }
        if check_error.is_none() {
            *check_error = super::link::check_host_platform(&manifest, cfg).err();
        }
    }
    Ok(Some(manifest))
}

// Directory installs bypass the staged registry tree. Review every local
// target before publishing the first link, even during a global preview.
fn review_local_scripts(
    cfg: &Config,
    base: &Path,
    nodes: &[serde_json::Value],
    report: &mut Report,
) -> Result<(), String> {
    use crate::utils::resolve_allow_scripts::{Mode, policy};
    use modpkg_arborist::install_scripts::get_install_scripts;
    use modpkg_arborist::unreviewed_scripts::{collect_with, strict_error};
    if nodes.is_empty() {
        return Ok(());
    }
    let rules = policy(cfg, base, Mode::Global)?;
    let pending = collect_with(Some(nodes), &rules, Default::default(), |node| {
        let path = node["path"].as_str().map(Path::new);
        get_install_scripts(&node["package"], None, Some(false), false, path)
    });
    if !pending.is_empty() && cfg.get("strict-allow-scripts") == Some("true") {
        let hint = "Allow them with `--allow-scripts`, or bypass this check with `--dangerously-allow-all-scripts`.";
        return Err(strict_error(&pending, Some(hint)).to_string());
    }
    let entries = pending
        .into_iter()
        .map(|entry| {
            let pkg = &entry.node["package"];
            json!({
                "name":pkg["name"],"version":pkg["version"],
                "path":entry.node["path"],"scripts":entry.scripts
            })
        })
        .collect();
    report.scripts(base, entries);
    Ok(())
}

// Arborist collects user requests before reification. Named requests
// share a single dependency edge. add-rm-pkg-deps keeps a preceding
// selector for "*", and explicit tags resolve after synchronous ranges.
fn install_requests<'a>(
    specs: Vec<&'a String>,
    cfg: &Config,
    base: &Path,
    report: &mut Report,
) -> Result<Vec<&'a String>, String> {
    let batch = specs.len() > 1;
    let bypass = cfg.source("dangerously-allow-all-scripts") == Some(Source::Cli)
        && cfg.get("dangerously-allow-all-scripts") == Some("true");
    let review = !bypass && cfg.get("ignore-scripts") != Some("true");
    let strict = cfg.get("strict-allow-scripts") == Some("true");
    let mut nodes = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut requests = Vec::with_capacity(specs.len());
    let mut slots = std::collections::HashMap::<String, (usize, bool)>::new();
    let mut check_error = None;
    for raw in specs {
        if raw.is_empty() {
            return Err(super::help::usage_error("install", ""));
        }
        let arg = npa(raw, Path::new(".")).map_err(super::install::argument_error)?;
        // A later platform mismatch must not mask a first manifest error.
        let directory = arg.kind == Kind::Directory;
        let local = if batch || (review && directory) {
            preflight_local(cfg, base, &arg, &mut check_error)?
        } else {
            None
        };
        if review
            && (directory || strict)
            && let Some(pkg) = local
            && let Some(source) = &arg.fetch_spec
            && seen.insert(source.clone())
        {
            // Reuse the validated manifest. Local archives need a strict
            // check before earlier requests publish, but get their regular
            // report from the staged tree. Only directories have a path
            // where binding.gyp may be inspected without extraction.
            nodes.push(json!({
                "root":{"path":base},"resolved":source,"path":directory.then_some(source),
                "isRegistryDependency":false,"package":pkg
            }));
        }
        if let Some(name) = arg.name
            && matches!(
                arg.kind,
                Kind::Tag | Kind::Range | Kind::Version | Kind::Alias
            )
        {
            super::link::check(&name)?;
            let tag = arg.kind == Kind::Tag;
            if let Some((index, resolved_tag)) = slots.get_mut(&name) {
                if tag || (!*resolved_tag && arg.raw_spec != "*") {
                    requests[*index] = raw;
                    *resolved_tag = tag;
                }
                continue;
            }
            slots.insert(name, (requests.len(), tag));
        }
        requests.push(raw);
    }
    if let Some(error) = check_error {
        return Err(error);
    }
    review_local_scripts(cfg, base, &nodes, report)?;
    // npm/cli install.js preflights the entire ideal tree. Global installs
    // stage requests separately, so review registry graphs and transitive
    // archive dependencies before publishing any preceding request. Reify
    // still verifies the selected graph and extracted payload on the real pass.
    if batch && review && strict && cfg.get("dry-run") != Some("true") {
        for spec in &requests {
            let arg = npa(spec, Path::new(".")).map_err(super::install::argument_error)?;
            if arg.kind != Kind::Directory {
                install_tree(cfg, base, spec, true, None, Refresh::Preflight, None)?;
            }
        }
    }
    Ok(requests)
}

struct GlobalOptions<'a> {
    cfg: Config,
    prefix: Option<&'a str>,
    specs: Vec<&'a String>,
}

fn global_options(args: &[String]) -> Result<GlobalOptions<'_>, String> {
    let mut specs = Vec::new();
    let mut flags = Vec::new();
    let mut scope = std::collections::BTreeMap::new();
    let mut prefix = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" => {
                specs.extend(it);
                break;
            }
            "-g" | "--global" => {
                scope.insert("global".into(), "true".into());
            }
            "--location=global" => {
                scope.insert("location".into(), "global".into());
            }
            "--prefix" => prefix = Some(it.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => prefix = Some(&s[9..]),
            flag if super::ci::takes_value(flag) => {
                flags.push(arg.clone());
                flags.push(it.next().ok_or("Missing value")?.clone());
            }
            s if s != "-" && s.starts_with('-') => flags.push(arg.clone()),
            _ => specs.push(arg),
        }
    }
    // Load the global scope before reading config files. A CLI prefix
    // selects its etc/npmrc, while the caller's project npmrc is ignored.
    let cfg = super::ci::global_config(&flags, prefix, scope)?;
    Ok(GlobalOptions { cfg, prefix, specs })
}

// Global mode is rejected before opening a tree. Resolve output settings
// from the same prefix and CLI arguments as an allowed global command.
pub(super) fn configure_rejection(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let args = super::workspaces::global_args(args)?;
    let options = global_options(&args)?;
    exit.configure_output(&options.cfg);
    Ok(())
}

pub fn run(cmd: &str, args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    run_with_config(cmd, args, exit).map(drop)
}

pub(super) fn run_with_config(
    cmd: &str,
    args: &[String],
    exit: &mut ExitHandler,
) -> Result<(Config, Option<PathBuf>), String> {
    let composite = cmd == "install-test";
    let cmd = if composite { "install" } else { cmd };
    let args = super::workspaces::global_args(args)?;
    if !matches!(cmd, "install" | "uninstall" | "update") {
        return Err(format!("ENOTSUP: global {cmd}"));
    }
    let GlobalOptions {
        cfg,
        prefix,
        mut specs,
    } = global_options(&args)?;
    exit.configure_output(&cfg);
    crate::base_cmd::warn_force(&cfg);
    super::install::warn_update_depth(cmd, &cfg);
    let lock_only = cfg.get("package-lock-only") == Some("true");
    // install.js resolves an explicit npm self-update before filtering
    // operands or entering Arborist's global lockfile checks.
    if cmd == "install" {
        preflight_npm(&cfg, &specs)?;
    }
    // npm resolves an explicit relative prefix against the invoking cwd.
    // Use the same absolute CLI value as the prefix config and lifecycle
    // environment. Keep unsafe or ambiguous inputs on the rejection path.
    let prefix = prefix.map(|raw| {
        if Path::new(raw).is_absolute()
            || raw.trim().is_empty()
            || raw.contains(['\r', '\n'])
            || cfg.source("prefix") != Some(Source::Cli)
            || cfg.interpolated("prefix")
        {
            return raw;
        }
        cfg.get("prefix")
            .filter(|path| !Path::new(path).ancestors().any(Path::is_symlink))
            .unwrap_or(raw)
    });
    // npm filters the destination before inferring "." for a bare global install.
    if cmd == "install"
        && !specs.is_empty()
        && let Some(destination) = prefix.or_else(|| cfg.get("prefix"))
    {
        let cwd = std::env::current_dir().map_err(io_error)?;
        let destination = Path::new(destination);
        specs.retain(|arg| super::workspaces::resolved_filter(&cwd, arg) != destination);
    }
    // npm validates the whole request before Arborist can reject a
    // global lockfile-only operation or inspect a preceding package.
    if cmd == "install" && specs.iter().any(|arg| arg.is_empty()) {
        return Err(super::help::usage_error("install", ""));
    }
    let mut local = None;
    let inferred;
    if specs.is_empty() && cmd == "install" {
        // npm install -g with no operands links the current project.
        // Unlike an explicit empty argument, the inferred "." is a valid
        // request. Missing project metadata is a filesystem error.
        let cwd = std::env::current_dir().map_err(io_error)?;
        let file = cwd.join("package.json");
        if !lock_only && !file.try_exists().map_err(io_error)? {
            return Err(crate::utils::error_message::missing_manifest(&file));
        }
        inferred = ".".to_owned();
        specs.push(&inferred);
    } else if specs.is_empty() && cmd == "uninstall" {
        // npm's loadLocalPrefix honors a CLI --prefix even in global
        // mode. An inherited prefix only selects the global store.
        let root = if let Some(path) = prefix {
            let path = Path::new(path);
            if !path.is_absolute() || path.is_symlink() {
                return Err("Expected an absolute global prefix without symlinks".into());
            }
            path.to_owned()
        } else {
            super::prefix::local_prefix()?
        };
        if root
            .join("package.json")
            .symlink_metadata()
            .is_err_and(|e| {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                )
            })
        {
            return Err(super::help::usage_error("uninstall", ""));
        }
        // uninstall.js normalizes localPrefix before Arborist checks the
        // global lockfile policy. Never infer a removal from a broken project.
        let mut pkg = PackageJson::load_for_normalize(&root)?;
        pkg.normalize()?;
        // Uninstall infers a raw operand, which Arborist passes to npa
        // only after rejecting a global lockfile-only request.
        if !lock_only {
            use serde_json::Value;
            inferred = match pkg.content.get("name") {
                Some(Value::String(name)) => name.clone(),
                None => {
                    let message = "Cannot read properties of undefined (reading 'indexOf')";
                    return Err(message.into());
                }
                Some(Value::Null) => {
                    return Err("Cannot read properties of null (reading 'name')".into());
                }
                Some(Value::Bool(_) | Value::Number(_)) => {
                    return Err("arg.indexOf is not a function".into());
                }
                // Never reinterpret a structured field as a package request.
                _ => return Err(super::help::usage_error("uninstall", "")),
            };
            specs.push(&inferred);
            local = Some(root);
        }
    }
    if lock_only {
        return Err("ESHRINKWRAPGLOBAL: cannot generate lockfile for global packages".into());
    }
    if matches!(cmd, "uninstall" | "update") {
        // A named global update validates its requests here. An update
        // without names discovers them in the prefix below instead.
        let _preparing = (cmd == "update" && !specs.is_empty())
            .then(modpkg_arborist::timing::start_user_requests);
        for name in &specs {
            super::install::check_edit_arg(cmd, name)?;
        }
    }
    if specs.is_empty() && cmd != "update" {
        return Err(format!("EUSAGE: mod {cmd} -g <package>"));
    }
    if prefix.is_none() && cfg.source("prefix") == Some(Source::Project) {
        return Err("Unsupported project prefix".into());
    }
    // An explicit CLI prefix also selects the test manifest. An inherited
    // prefix controls the global store only.
    let script_prefix = prefix.filter(|_| composite).map(PathBuf::from);
    let prefix = PathBuf::from(
        prefix
            .or_else(|| cfg.get("prefix"))
            .ok_or("Missing prefix")?,
    );
    let base = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("lib")
    };
    if !prefix.is_absolute() || prefix.is_symlink() || base.is_symlink() {
        return Err("Expected an absolute global prefix without symlinks".into());
    }
    // Arborist reify creates the global root even when an update or
    // removal selects no packages. Never manufacture node_modules here.
    if matches!(cmd, "update" | "uninstall")
        && cfg.get("dry-run") != Some("true")
        && !base.try_exists().map_err(io_error)?
    {
        if base.ancestors().any(Path::is_symlink) {
            return Err("Expected an absolute global prefix without symlinks".into());
        }
        fs::create_dir_all(&base).map_err(io_error)?;
    }
    let mut report = Report::new(&cfg);
    if cmd == "update" {
        let mut links = Vec::new();
        let mut retained = std::collections::HashSet::new();
        if specs.is_empty() {
            let names = {
                let _preparing = modpkg_arborist::timing::start_user_requests();
                scan_installed_names(&base.join("node_modules"), true, Some(&mut links))?
            };
            // Finish scanning before any link replacement changes the directory.
            let dry = cfg.get("dry-run") == Some("true");
            for (path, name) in &links {
                report_dangling_link(path, name, &mut report, dry)?;
            }
            for name in names {
                let changed = update_one(&cfg, &base, &name, true, &mut report)?;
                if !changed && report.counts_funding() {
                    retained.insert(name);
                }
            }
        } else {
            // Unlike add/rm, an update does not restrict the actual tree
            // to explicit requests. Include other roots without updating them.
            if report.counts_funding() {
                let modules = base.join("node_modules");
                retained.extend(scan_installed_names(&modules, false, Some(&mut links))?);
            }
            // npm marks each requested package once. Keep first-seen
            // order without cloning names or repeating a staged update.
            let deduplicate = specs.len() > 1;
            let mut seen = std::collections::HashSet::new();
            for name in specs {
                if (!deduplicate || seen.insert(name))
                    && update_one(&cfg, &base, name, false, &mut report)?
                {
                    retained.remove(name);
                }
            }
        }
        // Staged releases already contributed their projected tree.
        // An unreadable unrelated branch must not fail a completed edit.
        if !retained.is_empty()
            && let Ok(tree) = Arborist::new_global(&base, &[])
                .and_then(|arb| arb.load_global_actual(|name| retained.contains(name)))
        {
            report.retained_funding(&tree);
        }
        if report.counts_funding() {
            for (path, name) in links {
                // Read only the package's regular manifest. Never follow
                // bins or traverse the target's dependency directories.
                let manifest = path.join("package.json");
                if path.is_symlink()
                    && manifest.symlink_metadata().is_ok_and(|m| m.is_file())
                    && let Ok(pkg) = PackageJson::load(&path)
                    && pkg.content["name"] == name
                {
                    report.funding(&name, pkg.content["version"].as_str(), &pkg.content);
                }
            }
        }
    } else if cmd == "uninstall" {
        let dry = cfg.get("dry-run") == Some("true");
        let mut paths = Vec::new();
        let mut dangling = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for name in specs {
            if seen.insert(name) {
                let count = plan_removal(
                    &base,
                    name,
                    local.as_deref(),
                    &mut paths,
                    &mut dangling,
                    &mut report.details,
                )?;
                report.removal(count);
            }
        }
        // Validate all selected packages before retiring any package or bin.
        if !dry && !paths.is_empty() {
            replace(&base, &paths, |retired| {
                // Check the moved entry itself. A replaced directory or
                // changed link must roll back the entire removal batch.
                for (index, target) in dangling {
                    let raw = fs::read_link(retired.join(index.to_string())).map_err(io_error)?;
                    if raw.as_os_str() != target.as_os_str() {
                        return Err("EINVALIDLOCATION: global link changed".into());
                    }
                }
                Ok(())
            })?;
        }
    } else {
        let dry = cfg.get("dry-run") == Some("true");
        let mut check_error = None;
        let requests = install_requests(specs, &cfg, &base, &mut report)?;
        let command = if composite { "install-test" } else { "install" };
        for spec in requests {
            if let Err(error) = install_tree(
                &cfg,
                &base,
                spec,
                dry,
                None,
                Refresh::Install(command),
                Some(&mut report),
            ) {
                // A preview can finish resolving requests before reporting
                // incompatible engines or platforms, like Arborist's #buildDeps.
                let incompatible =
                    error.starts_with("EBADENGINE: ") || error.starts_with("EBADPLATFORM: ");
                if !dry || !incompatible {
                    return Err(error);
                }
                check_error.get_or_insert(error);
            }
        }
        if let Some(error) = check_error {
            return Err(error);
        }
    }
    report.print(&cfg);
    Ok((cfg, script_prefix))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn deep_leaf_rejects_a_redirected_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("parent");
        let nested = parent.join("node_modules/one/node_modules");
        fs::create_dir_all(&nested).unwrap();
        let leaf = LeafUpdate {
            name: "@scope/pkg".into(),
            path: "one/node_modules/@scope/pkg".into(),
            previous: None,
            wanted: "1.0.0".into(),
        };
        assert_eq!(
            leaf.destination(&parent).unwrap(),
            nested.join("@scope/pkg")
        );
        std::os::unix::fs::symlink(tmp.path(), nested.join("@scope")).unwrap();
        assert!(leaf.destination(&parent).is_err());
        assert!(!tmp.path().join("pkg").exists());
    }
}
