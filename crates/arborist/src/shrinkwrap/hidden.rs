//! Hidden package-lock cache. Validate against independently observed paths;
//! never visit a filesystem location supplied solely by a lock entry.
use crate::{Error, Shrinkwrap, Tree};
use serde_json::Value;
use std::{collections::HashSet, fs, io::Write, path::Path};

impl Tree {
    /// npm/cli shrinkwrap.js builds the project header during a public
    /// save. A hidden-only commit retains the loaded header, including
    /// absent keys, or starts without one when package-lock is disabled.
    pub fn retain_unsaved_header(&mut self, reference: Option<&super::InstallReference<'_>>) {
        self.unsaved_header = Some(
            reference
                .map(|r| r.original.header.clone())
                .unwrap_or_default(),
        );
    }

    pub fn hidden_lockfile(&self) -> Result<Value, Error> {
        let flags = self.calc_dep_flags(crate::Flags::default());
        self.hidden_lockfile_for(&flags, &indexmap::IndexSet::new())
    }

    pub(crate) fn hidden_lockfile_for(
        &self,
        flags: &indexmap::IndexMap<&str, crate::Flags>,
        inert: &indexmap::IndexSet<String>,
    ) -> Result<Value, Error> {
        let capacity = flags.len().saturating_sub(inert.len()).saturating_sub(1);
        self.package_table_with_flags(super::PackageTable::Hidden, capacity, |loc| {
            if inert.contains(loc) {
                // An incompatible optional file: link is removed, but its
                // physical target remains on disk. npm keeps that target's
                // metadata when it has a version (Shrinkwrap.commit).
                if loc.starts_with("node_modules/") || !flags[loc].optional {
                    return None;
                }
                let target = self.inventory.get(loc)?;
                if !target.is_top()
                    || target.target.is_some()
                    || target.version().is_empty()
                    || !self.inventory.query("realpath", Some(loc)).any(|link| {
                        link.target.as_deref() == Some(loc) && inert.contains(&link.location)
                    })
                {
                    return None;
                }
            }
            Some(flags[loc])
        })
    }

    pub(crate) fn write_hidden(
        lock: &Value,
        modules: &Path,
        reference: &[u8],
    ) -> Result<(), Error> {
        let data = Shrinkwrap::render(lock, reference)?;
        let mut file = fs::File::create_new(modules.join(".package-lock.json"))
            .map_err(|e| Error::new("EIO", e.to_string()))?;
        file.write_all(data.as_bytes())
            .map_err(|e| Error::new("EIO", e.to_string()))
    }
}

impl Shrinkwrap {
    pub(crate) fn refresh_hidden_workspace(
        meta: &mut serde_json::Map<String, Value>,
        manifest: &Value,
    ) {
        if let Some(version) = manifest["version"].as_str() {
            meta.insert("version".into(), version.into());
        } else {
            meta.shift_remove("version");
        }
        // Node.hasInstallScript reflects the current package, even under
        // --ignore-scripts. A prepare hook by itself is not an install hook.
        if manifest["hasInstallScript"] == true
            || ["preinstall", "install", "postinstall"].iter().any(|key| {
                manifest["scripts"][key]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            })
        {
            meta.insert("hasInstallScript".into(), true.into());
        } else {
            meta.shift_remove("hasInstallScript");
        }
    }

    pub fn load_hidden(root: &Path, actual: &Tree) -> Result<Self, Error> {
        Self::read_hidden(root, actual, false)
    }

    pub(crate) fn read_hidden(
        root: &Path,
        actual: &Tree,
        allow_early_stale: bool,
    ) -> Result<Self, Error> {
        let modules = root.join("node_modules");
        let path = modules.join(".package-lock.json");
        let stale = |s: String| Error::new("ESTALE", s);
        let io = |e: std::io::Error| Error::new("EIO", e.to_string());
        let modules_meta = modules.symlink_metadata().map_err(io)?;
        if !modules_meta.is_dir() {
            return Err(stale("Invalid node_modules".into()));
        }
        let meta = path.symlink_metadata().map_err(io)?;
        if !meta.is_file() {
            return Err(stale("Invalid hidden lockfile".into()));
        }
        let time = meta.modified().map_err(io)?;
        // loadActual discards any cache error. Reject a known stale root
        // before reading the file, but preserve parse errors for direct
        // callers. Still recheck the root after parsing on a possible hit.
        if allow_early_stale && modules_meta.modified().is_ok_and(|mtime| mtime > time) {
            return Err(stale("out of date, updated: node_modules".into()));
        }
        let data = Self::decode_document(&fs::read(&path).map_err(io)?)?;
        let lock = Self::from_json(data)?;
        // Borrow paths from the independently observed inventory. A large
        // flat install otherwise allocates the same absolute parent for
        // each dependency and keeps all absolute child paths alive.
        let mut dirs = HashSet::from([Path::new("node_modules")]);
        let mut store_slots = HashSet::new();
        let mut matched = 0;
        for (loc, node) in actual.inventory.iter() {
            if loc.is_empty() {
                continue;
            }
            if !loc.split('/').all(|part| {
                !part.is_empty() && !matches!(part, "." | "..") && !part.contains(['\\', ':'])
            }) {
                return Err(stale(format!("invalid location: {loc}")));
            }
            // npm assertNoNewer ignores dangling links without a lock entry.
            // A missing target named by the lock must still invalidate it.
            let Some(entry) = lock.packages.get(loc) else {
                if node.errors.iter().any(|error| error.code == "ENOENT") {
                    let path = root.join(loc);
                    if path.is_symlink()
                        && path
                            .metadata()
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    {
                        continue;
                    }
                }
                return Err(stale(format!("missing from lockfile: {loc}")));
            };
            matched += 1;
            // Replacing a manifest in place need not change the directory
            // mtime. A fresh cache cannot override a conflicting identity
            // or provenance already established by the installed package.
            let installed = node.target.is_none() && !node.is_top();
            let changed = installed
                && entry
                    .get("name")
                    .map_or(Some(node.name.as_str()), Value::as_str)
                    != Some(node.package_name());
            // read_actual copies these fields as a pair from a valid cache.
            // A malformed value must invalidate the cache, not look absent
            // during comparison and then replace the installed provenance.
            let invalid_source = node.target.is_none()
                && [("integrity", "_integrity"), ("resolved", "_resolved")]
                    .iter()
                    .any(|&(key, internal)| {
                        let Some(value) = entry.get(key) else {
                            return false;
                        };
                        let Some(locked) = value.as_str() else {
                            return true;
                        };
                        installed
                            && node.package[key]
                                .as_str()
                                .or_else(|| node.package[internal].as_str())
                                .is_some_and(|source| source != locked)
                    });
            if changed
                || invalid_source
                || !entry.is_object()
                || !node.errors.is_empty()
                || node.target.is_some() != (entry["link"] == true)
                || node
                    .target
                    .as_ref()
                    .is_some_and(|target| entry["resolved"] != target.as_str())
                || (node.target.is_none() && node.package["version"] != entry["version"])
            {
                return Err(stale(format!("metadata changed: {loc}")));
            }
            if let Some(slot) = node.store_slot() {
                store_slots.insert(slot);
                dirs.insert(Path::new(slot));
            }
            let dir = Path::new(loc);
            if let Some(parent) = dir.parent() {
                // A single-component workspace has the project as parent.
                let name = if parent.as_os_str().is_empty() {
                    root
                } else {
                    parent
                };
                if name.ends_with("node_modules")
                    || name
                        .file_name()
                        .is_some_and(|p| p.to_string_lossy().starts_with('@'))
                {
                    dirs.insert(parent);
                }
            }
            dirs.insert(dir);
        }
        let mut dir = modules;
        for relative in dirs {
            dir.clear();
            dir.push(root);
            if !relative.as_os_str().is_empty() {
                dir.push(relative);
            }
            if dir.symlink_metadata().map_err(io)?.modified().map_err(io)? > time {
                return Err(stale(format!(
                    "out of date, updated: {}",
                    dir.strip_prefix(root).unwrap_or(&dir).display()
                )));
            }
        }
        // Each distinct inventory location above matched one lock key.
        // Only unmatched records need the reverse scan (including store
        // slots). Ignored dangling links never contribute to this count.
        if matched == lock.packages.len() {
            return Ok(lock);
        }
        for (loc, meta) in &lock.packages {
            if store_slots.contains(loc.as_str())
                && meta.as_object().is_some_and(|obj| obj.is_empty())
            {
                continue;
            }
            if actual.inventory.get(loc).is_none() {
                return Err(stale(format!("missing from node_modules: {loc}")));
            }
        }
        Ok(lock)
    }
}

// Port of workspaces/arborist/test/shrinkwrap.js, "skip inert nodes in commit".
#[cfg(test)]
mod tests {
    use crate::{Arborist, Flags, Shrinkwrap};
    use serde_json::json;

    // npm/cli 7acc3775 lib/shrinkwrap.js load reads both lockfiles
    // through parse-conflict-json. npm 11.21.3 reuses the hidden cache
    // with up to two consecutive BOMs but not a third or a separated BOM.
    #[test]
    fn public_and_hidden_locks_share_the_bounded_bom_rule() {
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        fs::create_dir(&modules).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let actual = Arborist::new(root).load_actual_force().unwrap();
        let public = root.join("package-lock.json");
        let hidden = modules.join(".package-lock.json");
        let data = json!({"lockfileVersion":3,"packages":{}});
        for (prefix, valid) in [
            ("", true),
            ("\u{feff}", true),
            ("\u{feff}\u{feff}", true),
            ("\u{feff}\u{feff}\u{feff}", false),
            ("\u{feff} \u{feff}", false),
        ] {
            let bytes = format!("{prefix}{data}");
            fs::write(&public, &bytes).unwrap();
            fs::write(&hidden, &bytes).unwrap();
            let time = modules.metadata().unwrap().modified().unwrap();
            fs::File::options()
                .write(true)
                .open(&hidden)
                .unwrap()
                .set_modified(time)
                .unwrap();
            let disk = Shrinkwrap::load(root);
            let cache = Shrinkwrap::load_hidden(root, &actual);
            for lock in [disk, cache] {
                if valid {
                    assert_eq!(lock.unwrap().version, 3);
                } else {
                    assert_eq!(lock.unwrap_err().code, "EJSONPARSE");
                }
            }
        }
    }

    #[test]
    fn stale_modules_short_circuit_only_for_cache_lookups() {
        use std::{fs, time::UNIX_EPOCH};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let modules = root.join("node_modules");
        fs::create_dir(&modules).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        let arb = Arborist::new(root);
        let actual = arb.load_actual_force().unwrap();
        let path = modules.join(".package-lock.json");
        fs::write(&path, "{").unwrap();
        let set_time = |time| {
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(time)
                .unwrap();
        };
        set_time(UNIX_EPOCH);
        let error = Shrinkwrap::read_hidden(root, &actual, true).unwrap_err();
        assert_eq!(error.code, "ESTALE");
        assert_eq!(error.message, "out of date, updated: node_modules");
        let error = Shrinkwrap::load_hidden(root, &actual).unwrap_err();
        assert_eq!(error.code, "EJSONPARSE");
        let directory_time = modules.metadata().unwrap().modified().unwrap();
        set_time(directory_time);
        let error = Shrinkwrap::read_hidden(root, &actual, true).unwrap_err();
        assert_eq!(error.code, "EJSONPARSE");
    }

    // npm/cli 7acc3775 test/shrinkwrap.js "skip inert nodes in commit"
    // and lib/diff.js diffNode. An ordinary omit affects only the link.
    #[test]
    fn omitted_local_links_keep_the_physical_target_in_both_locks() {
        for (field, flag) in [
            ("devDependencies", "dev"),
            ("optionalDependencies", "optional"),
            ("peerDependencies", "peer"),
        ] {
            for versioned in [false, true] {
                let mut lib = json!({"name":"lib"});
                if versioned {
                    lib["version"] = json!("1.0.0");
                }
                let lock = Shrinkwrap::from_json(json!({
                    "lockfileVersion":3,
                    "packages":{
                        "":{"name":"project",(field):{"lib":"file:lib"}},
                        "lib":lib,
                        "node_modules/lib":{"link":true,"resolved":"lib"}
                    }
                }))
                .unwrap();
                let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
                let flags = tree.calc_dep_flags(Flags::default());
                for omit in [false, true] {
                    let options = crate::ReifyOptions {
                        omit: Flags {
                            dev: omit && flag == "dev",
                            optional: omit && flag == "optional",
                            peer: omit && flag == "peer",
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let inert = tree.inert(options).unwrap();
                    let hidden = tree.hidden_lockfile_for(&flags, &inert).unwrap();
                    let rows = &hidden["packages"];
                    assert_eq!(rows["lib"][flag], true);
                    assert_eq!(rows.get("node_modules/lib").is_none(), omit);
                    for apply in [false, true] {
                        let result = tree.versionless_lock_omissions(options, apply);
                        let skipped = result.unwrap();
                        let expected = apply && omit && !versioned;
                        assert_eq!(skipped.contains("node_modules/lib"), expected);
                        assert!(!skipped.contains("lib"));
                    }
                }
            }
        }
    }

    // npm/cli 7acc3775 test/shrinkwrap.js "skip inert nodes in commit"
    // extended to an optional local dependency after checkPlatform.
    #[test]
    fn incompatible_link_retains_only_a_versioned_physical_target() {
        for versioned in [false, true] {
            let mut packages = json!({
                "":{
                    "name":"project","dependencies":{"leaf":"file:leaf"},
                    "optionalDependencies":{"lib":"file:lib","archive":"1"}
                },
                "lib":{
                    "name":"lib","os":["unsupported-test-os"],
                    "dependencies":{"leaf":"file:../leaf"}
                },
                "leaf":{"name":"leaf","version":"1.0.0"},
                "node_modules/lib":{"link":true,"resolved":"lib"},
                "node_modules/leaf":{"link":true,"resolved":"leaf"},
                "node_modules/archive":{"version":"1.0.0","os":["unsupported-test-os"]}
            });
            if versioned {
                packages["lib"]["version"] = json!("1.0.0");
            }
            let data = json!({"lockfileVersion":3,"packages":packages});
            let lock = Shrinkwrap::from_json(data).unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let flags = tree.calc_dep_flags(Flags::default());
            let inert = tree.inert(crate::ReifyOptions::default()).unwrap();
            assert!(inert.contains("lib"));
            assert!(inert.contains("node_modules/lib"));
            assert!(inert.contains("node_modules/archive"));
            let hidden = tree.hidden_lockfile_for(&flags, &inert).unwrap();
            let rows = &hidden["packages"];
            assert!(rows.get("node_modules/lib").is_none());
            assert!(rows.get("node_modules/archive").is_none());
            assert_eq!(rows["node_modules/leaf"]["link"], true);
            assert_eq!(rows["leaf"]["version"], "1.0.0");
            assert_eq!(rows.get("lib").is_some(), versioned);
            if versioned {
                assert_eq!(rows["lib"]["optional"], true);
                assert_eq!(rows["lib"]["dependencies"]["leaf"], "file:../leaf");
            }
        }
    }

    #[test]
    fn skip_inert_nodes_in_commit() {
        let broken = "node_modules/esbuild/node_modules/@esbuild/aix-ppc64";
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":{"name":"proxy-registry-repro","version":"1.0.0","devDependencies":{"esbuild":"^0.27.0"},"optionalDependencies":{"my-local-optional":"*","my-disk-optional":"*"}},
            "node_modules/esbuild":{"version":"0.27.7","optionalDependencies":{"@esbuild/linux-x64":"0.27.7","@esbuild/aix-ppc64":"0.27.7"}},
            "node_modules/@esbuild/linux-x64":{"version":"0.27.7"},
            (broken):{"optional":true},
            "node_modules/my-local-optional":{"resolved":"file:../my-local-optional"},
            "node_modules/my-disk-optional":{}
        }})).unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        let hidden = tree
            .hidden_lockfile_for(&flags, &[broken.to_owned()].into_iter().collect())
            .unwrap();
        let packages = &hidden["packages"];
        assert!(packages.get(broken).is_none());
        assert_eq!(
            packages["node_modules/@esbuild/linux-x64"]["version"],
            "0.27.7"
        );
        assert_eq!(
            packages["node_modules/my-local-optional"]["resolved"],
            "file:../my-local-optional"
        );
        assert_eq!(packages["node_modules/my-disk-optional"]["optional"], true);
    }
}
