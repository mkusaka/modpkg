//! Installed-graph filtering for workspace prune. Only filesystem locations
//! observed by load_actual are ever passed to the retirement transaction.
use super::io_error;
use crate::arborist::{local, reify, workspace_modules};
use crate::{EdgeType, Error, FilteredDiff, Flags, Tree};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::{fs, io, path::Path};

pub(super) fn check_modules(root: &Path) -> Result<(), Error> {
    let modules = root.join("node_modules");
    match modules.symlink_metadata() {
        Ok(meta) if meta.is_dir() => match modules.join(".package-lock.json").symlink_metadata() {
            Ok(info) if info.is_file() => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(_) => Err(Error::new(
                "EINVALIDLOCATION",
                "node_modules/.package-lock.json",
            )),
            Err(err) => Err(io_error(err)),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(Error::new("EINVALIDLOCATION", "node_modules")),
        Err(err) => Err(io_error(err)),
    }
}

pub(super) fn prepare(
    root: &Path,
    tree: &mut Tree,
    names: Option<&[String]>,
    include_root: bool,
    omit: Flags,
    dry_run: bool,
) -> Result<(Vec<String>, Option<Value>), Error> {
    let project = tree
        .root()
        .ok_or_else(|| Error::new("ENOENT", "package.json"))?;
    let workspaces = workspace_modules::workspace_paths(project);
    let requested = names.map(|list| list.iter().map(String::as_str).collect::<HashSet<_>>());
    if requested.as_ref().is_some_and(|set| {
        set.is_empty()
            || set.iter().any(|name| {
                !project.edges_out.get(*name).is_some_and(|edge| {
                    edge.kind == EdgeType::Workspace && edge.raw_spec != "file:"
                })
            })
    }) {
        return Err(Error::new(
            "EWORKSPACES",
            "Unknown or empty workspace selection",
        ));
    }
    workspace_modules::check(root, &workspaces)?;
    let mut missing = Vec::new();
    for edge in project
        .edges_out
        .values()
        .filter(|e| e.kind == EdgeType::Workspace)
    {
        let Some(path) = edge
            .raw_spec
            .strip_prefix("file:")
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !tree.inventory.get(path).is_some_and(|node| {
            node.target.is_none() && node.package_name() == edge.name && node.errors.is_empty()
        }) {
            return Err(Error::new("EINVALIDLOCATION", path));
        }
        if let Some(slot) = &edge.to {
            if tree
                .inventory
                .get(slot)
                .and_then(|node| node.target.as_deref())
                != Some(path)
            {
                return Err(Error::new("EINVALIDLOCATION", slot));
            }
        } else {
            missing.push((edge.name.clone(), path.to_owned()));
        }
    }

    // A member may already have installed dependencies but no root link.
    // Seed reachability at its declared target without inventing a physical
    // link in the returned snapshot or authorizing a lockfile-only target.
    for (name, path) in &missing {
        tree.inventory.nodes[""].edges_out[name].to = Some(path.clone());
    }
    let result = plan(
        root,
        tree,
        &workspaces,
        requested.as_ref(),
        include_root,
        omit,
    )
    .and_then(|removals| {
        let cache = if dry_run {
            None
        } else {
            hidden(root, tree, &removals)?
        };
        Ok((removals, cache))
    });
    for (name, _) in missing {
        tree.inventory.nodes[""].edges_out[&name].to = None;
    }
    result
}

fn check_removal(
    root: &Path,
    tree: &Tree,
    workspaces: &BTreeSet<String>,
    loc: &str,
    link_target: Option<&str>,
) -> Result<(), Error> {
    let (base, relative) = if loc.starts_with("node_modules/") {
        ("", loc)
    } else {
        workspace_modules::split(loc, workspaces)
            .ok_or_else(|| Error::new("EINVALIDLOCATION", loc))?
    };
    reify::validate_parents(relative, |part| {
        let path = if base.is_empty() {
            part.to_owned()
        } else {
            format!("{base}/{part}")
        };
        // validate_parents visits the final package too. Only that slot
        // may be the declared link being unlinked, never an ancestor.
        tree.inventory.get(&path).is_some_and(|node| {
            if path == loc {
                node.target.as_deref() == link_target
            } else {
                node.target.is_none()
            }
        })
    })?;
    let path = root.join(loc);
    let info = path.symlink_metadata().map_err(io_error)?;
    let resolved = path.canonicalize().map_err(io_error)?;
    let valid = match link_target {
        Some(target) => {
            info.is_symlink()
                && workspaces.contains(target)
                && resolved == root.join(target)
                && path.parent().is_some_and(|parent| {
                    parent.canonicalize().is_ok_and(|actual| actual == parent)
                })
        }
        None => info.is_dir() && resolved == path,
    };
    if !valid {
        return Err(Error::new("EINVALIDLOCATION", loc));
    }
    Ok(())
}

pub(super) struct DisabledPlan {
    pub(super) removals: Vec<String>,
    pub(super) cache: Option<Value>,
    pub(super) filtered: Vec<String>,
}

// build-ideal-tree.js prune() schedules workspace-only packages separately
// from the filtered reify diff. Only the latter changes filtered lock entries.
pub(super) fn disabled(
    root: &Path,
    tree: &Tree,
    workspaces: &BTreeSet<String>,
    omit: Flags,
    dry_run: bool,
) -> Result<DisabledPlan, Error> {
    workspace_modules::check(root, workspaces)?;
    let mut filtered = plan(root, tree, workspaces, Some(&HashSet::new()), true, omit)?;
    let cache = if dry_run {
        None
    } else {
        hidden(root, tree, &filtered)?
    };
    // Retain the filtered diff for reporting, but do not change the physical
    // removal plan, cache input, or any subsequent ownership checks.
    filtered.sort();
    let mut removals: BTreeSet<_> = filtered.iter().cloned().collect();
    let retained = tree.exclude_workspaces_dependency_set();
    let flags = tree.calc_dep_flags(Flags::default());
    for (loc, node) in tree.inventory.iter() {
        if tree.parent_of(loc).is_none()
            || tree.is_project_root(node)
            || node.inert()
            || retained.contains(loc)
            || flags[loc].extraneous
            || removals.contains(loc)
            || (!loc.starts_with("node_modules/")
                && workspace_modules::split(loc, workspaces).is_none())
        {
            continue;
        }
        if node.target.is_some() && !tree.is_workspace(node) {
            return Err(Error::new("EINVALIDLOCATION", loc));
        }
        check_removal(root, tree, workspaces, loc, node.target.as_deref())?;
        removals.insert(loc.to_owned());
    }
    let removals: Vec<_> = removals.into_iter().collect();
    check_subtrees(tree, &removals, |loc| {
        retained.contains(loc) && !tree.should_omit_at(loc, flags[loc], omit)
    })?;
    Ok(DisabledPlan {
        removals,
        cache,
        filtered,
    })
}

fn plan(
    root: &Path,
    tree: &Tree,
    workspaces: &BTreeSet<String>,
    requested: Option<&HashSet<&str>>,
    include_root: bool,
    omit: Flags,
) -> Result<Vec<String>, Error> {
    let (scope, mut protected) = if let Some(requested) = requested {
        let mut filters = Vec::new();
        let mut excluded = Vec::new();
        for edge in tree.inventory.nodes[""].edges_out.values() {
            let Some(node) = edge.to.as_deref().and_then(|loc| tree.inventory.get(loc)) else {
                continue;
            };
            let include = if edge.kind == EdgeType::Workspace {
                requested.contains(edge.name.as_str())
            } else {
                include_root
            };
            if include {
                filters.push(node);
            } else {
                excluded.push(node);
            }
        }
        let scope = FilteredDiff::installed_scope(tree, &filters, |_| false)?;
        // A dependent workspace outside the selection must not protect a
        // selected member's entire subtree. Preserve independently reachable
        // hoists without crossing the selected member's link.
        let protected = FilteredDiff::installed_scope(tree, &excluded, |node| {
            requested.contains(node.package_name()) && tree.is_workspace(node)
        })?;
        (scope, protected)
    } else {
        // With no workspace filter, npm also visits extraneous top-level
        // packages and the physical children of every declared member.
        let all = tree
            .inventory
            .iter()
            .filter_map(|(loc, _)| {
                (loc.starts_with("node_modules/")
                    || workspace_modules::split(loc, workspaces).is_some())
                .then_some(loc)
            })
            .collect::<HashSet<_>>();
        (all, HashSet::new())
    };
    let flags = tree.calc_dep_flags(Flags::default());
    // A shared hoist stays installed. An unused direct child of that
    // hoist is still in the selected diff, as in npm's Diff traversal.
    protected.retain(|loc| !flags[*loc].extraneous);
    let mut removals = Vec::new();
    for &loc in scope.difference(&protected) {
        let node = tree
            .inventory
            .get(loc)
            .ok_or_else(|| Error::new("EINVALIDLOCATION", loc))?;
        if workspaces.contains(loc) {
            continue;
        }
        if requested.is_none()
            && node.target.is_some()
            && !flags[loc].extraneous
            && !tree.should_omit_at(loc, flags[loc], omit)
        {
            // A retained local link does not grant ownership of its target.
            continue;
        }
        if let Some(target) = &node.target {
            if workspaces.contains(target) && tree.is_workspace(node) {
                continue;
            }
            // A selected member can keep a declared directory dependency.
            // This never authorizes retiring the link or pruning its target.
            if !flags[loc].extraneous
                && !tree.should_omit_at(loc, flags[loc], omit)
                && node.edges_in.iter().any(|(from, name)| {
                    let Some(owner) = tree.inventory.get(from) else {
                        return false;
                    };
                    workspaces.contains(from)
                        && requested.is_some_and(|names| names.contains(owner.package_name()))
                        && owner.edges_out.get(name).is_some_and(|edge| {
                            edge.to.as_deref() == Some(loc)
                                && local::edge_directory(edge).as_ref() == Some(target)
                                && tree.edge_valid(edge)
                        })
                })
            {
                continue;
            }
            return Err(Error::new("EINVALIDLOCATION", loc));
        }
        if !flags[loc].extraneous && !tree.should_omit_at(loc, flags[loc], omit) {
            if let Some(error) = node.errors.first() {
                return Err(error.clone());
            }
            continue;
        }
        check_removal(root, tree, workspaces, loc, None)?;
        removals.push(loc.to_owned());
    }
    if removals.is_empty() {
        return Ok(removals);
    }
    check_subtrees(tree, &removals, |loc| protected.contains(loc))?;
    Ok(removals)
}

fn check_subtrees(
    tree: &Tree,
    removals: &[String],
    protected: impl Fn(&str) -> bool,
) -> Result<(), Error> {
    // Retiring a directory also removes its physical children. Block
    // aliases, referenced targets and any protected subtree in that case.
    let targets: HashSet<_> = removals.iter().map(String::as_str).collect();
    let inside = |path: &str| {
        targets.contains(path)
            || path
                .match_indices('/')
                .any(|(i, _)| targets.contains(&path[..i]))
    };
    for (loc, node) in tree.inventory.iter() {
        let retiring_link = targets.contains(loc) && tree.is_workspace(node);
        if (inside(loc) && (protected(loc) || node.target.is_some() && !retiring_link))
            || node.target.as_deref().is_some_and(inside)
        {
            return Err(Error::new("EINVALIDLOCATION", loc));
        }
    }
    Ok(())
}

// Preserve the installed cache's source metadata and all unselected entries.
// It can be stale precisely because extra directories appeared after install.
// No path from the cache is used for filesystem access.

fn hidden(root: &Path, tree: &Tree, removals: &[String]) -> Result<Option<Value>, Error> {
    let targets: HashSet<_> = removals.iter().map(String::as_str).collect();
    let retired = |path: &str| {
        targets.contains(path)
            || path
                .match_indices('/')
                .any(|(i, _)| targets.contains(&path[..i]))
    };
    let bytes = match fs::read(root.join("node_modules/.package-lock.json")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(from_public(root, tree, retired));
        }
        Err(err) => return Err(io_error(err)),
    };
    let Ok(mut data) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(None);
    };
    let Some(packages) = data.get_mut("packages").and_then(Value::as_object_mut) else {
        return Ok(None);
    };
    let old = packages.len();
    packages.retain(|path, _| !retired(path) && tree.inventory.get(path).is_some());
    let mut changed = packages.len() != old;

    // reify.js reroots the actual nodes left outside the filter. This also
    // captures unselected extras which appeared after the last install.
    // Never use an installed manifest to infer provenance or extension pins.
    let flags = tree.calc_dep_flags(Flags::default());
    for (loc, node) in tree.inventory.iter() {
        if packages.contains_key(loc)
            || !flags[loc].extraneous
            || node.in_node_modules().is_none()
            || node.target.is_some()
            || node.is_in_store()
            || !node.errors.is_empty()
            || retired(loc)
        {
            continue;
        }
        let clean = super::installed_metadata(node);
        packages.insert(
            loc.to_owned(),
            crate::Shrinkwrap::meta_from_node(&clean, flags[loc])?,
        );
        changed = true;
    }
    if changed {
        packages.sort_keys();
    }
    Ok(changed.then_some(data))
}

// A missing cache is recoverable only when the public lock identifies
// every installed package which survives the filtered operation. Lock
// locations are lookup keys, never filesystem inputs.
fn from_public(root: &Path, tree: &Tree, retired: impl Fn(&str) -> bool) -> Option<Value> {
    let public = root.join("package-lock.json");
    if !root.join("node_modules").symlink_metadata().ok()?.is_dir()
        || !public.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let data: Value = serde_json::from_slice(&fs::read(public).ok()?).ok()?;
    if !matches!(data["lockfileVersion"].as_u64(), Some(2 | 3)) {
        return None;
    }
    let lock = crate::Shrinkwrap::from_json(data).ok()?;
    lock.validate_install_format().ok()?;
    let flags = tree.calc_dep_flags(Flags::default());
    let mut packages = serde_json::Map::new();
    for (loc, node) in tree.inventory.iter() {
        if loc.is_empty() || retired(loc) {
            continue;
        }
        if !node.errors.is_empty() || node.is_in_store() {
            return None;
        }
        let meta = if let Some(target) = &node.target {
            let meta = lock.packages.get(loc)?;
            if !tree.is_workspace(node)
                || meta["link"] != true
                || meta["resolved"] != target.as_str()
            {
                return None;
            }
            meta.clone()
        } else if flags[loc].extraneous && node.in_node_modules().is_some() {
            crate::Shrinkwrap::meta_from_node(&super::installed_metadata(node), flags[loc]).ok()?
        } else {
            let meta = lock.packages.get(loc)?;
            if !matches_installed(root, node, meta) {
                return None;
            }
            meta.clone()
        };
        packages.insert(loc.to_owned(), meta);
    }
    packages.sort_keys();
    let mut cache = serde_json::Map::new();
    for (field, value) in ["name", "version"].into_iter().zip(lock.header) {
        if let Some(value) = value {
            cache.insert(field.into(), value.into());
        }
    }
    cache.insert("lockfileVersion".into(), 3.into());
    cache.insert("requires".into(), true.into());
    cache.insert("packages".into(), Value::Object(packages));
    Some(Value::Object(cache))
}

fn matches_installed(root: &Path, node: &crate::Node, meta: &Value) -> bool {
    meta["link"] != true
        && meta
            .get("name")
            .map_or(Some(node.name.as_str()), Value::as_str)
            == Some(node.package_name())
        && node.package["version"] == meta["version"]
        && node.has_install_script() == (meta["hasInstallScript"] == true)
        && modpkg_bin_links::bins(&node.package) == modpkg_bin_links::bins(meta)
        && [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
        ]
        .iter()
        .all(|&field| crate::diff::same_declarations(&node.package[field], &meta[field]))
        && (!node.is_top()
            || crate::diff::same_declarations(
                &node.package["devDependencies"],
                &meta["devDependencies"],
            ))
        && ["integrity", "_integrity"].iter().all(|&field| {
            node.package
                .get(field)
                .is_none_or(|v| v == &meta["integrity"])
        })
        && ["resolved", "_resolved"].iter().all(|&field| {
            node.package.get(field).is_none_or(|v| {
                v == &meta["resolved"]
                    || (meta["resolved"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("file:"))
                        && v.as_str().is_some_and(|url| {
                            crate::consistent_resolve::consistent_resolve(
                                meta.get("resolved"),
                                root,
                                None,
                                false,
                            )
                            .as_deref()
                                == Some(url)
                        }))
            })
        })
}
