//! The preinstall, bins, install and postinstall queues of lib/arborist/rebuild.js.
use crate::{
    script_allowed::is_script_allowed, Arborist, Error, Flags, ReifyOptions, Shrinkwrap, Tree,
};
use modpkg_npm_package_arg::{resolve, Kind};
use modpkg_run_script::{run_script_pkg, script_command, RunOptions};
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Default)]
pub struct RebuildReport {
    pub scripts_run: Vec<(String, String)>,
    pub linked: Vec<PathBuf>,
    pub unreviewed: Vec<String>,
    pub unreviewed_scripts: Vec<Value>,
}

fn io_error(e: io::Error) -> Error {
    Error::new("EIO", e.to_string())
}

// npm's package-json normalization expands directories.bin using files
// from the package itself. Keep the remaining on-disk declarations intact.
pub(super) fn expand_bin_directory(path: &Path, manifest: &mut Value) -> Result<(), Error> {
    if manifest["bin"].is_null() && manifest["directories"]["bin"].is_string() {
        let mut pkg = modpkg_package_json::PackageJson::create(path);
        pkg.content = serde_json::json!({"directories":manifest["directories"]});
        pkg.normalize()
            .map_err(|e| Error::new("EINVALIDPACKAGEDATA", e))?;
        if let Some(bin) = pkg.content.get_mut("bin") {
            manifest["bin"] = bin.take();
        }
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct Task {
    pub location: String,
    pub path: PathBuf,
    pub manifest: Value,
    pub metadata: Value,
    pub flags: Flags,
    pub link: bool,
}

impl Task {
    fn has_script(&self, event: &str) -> bool {
        script_command(&RunOptions::new(&self.path, event), &self.manifest).is_some()
    }

    fn script_details(&self, tree: &Tree) -> Value {
        let mut scripts = serde_json::Map::new();
        for event in ["preinstall", "install", "postinstall", "prepare"] {
            if event == "prepare" && !self.link {
                continue;
            }
            let options = RunOptions::new(&self.path, event);
            if let Some(command) = script_command(&options, &self.manifest) {
                scripts.insert(event.to_owned(), command.into());
            }
        }
        let target = tree
            .inventory
            .get(&self.location)
            .and_then(|n| n.target.as_deref())
            .unwrap_or(&self.location);
        let source = crate::script_allowed::PolicySource::from_node(&self.metadata);
        let mut details = source.trusted_display(&self.manifest);
        details["path"] = target.into();
        details["scripts"] = scripts.into();
        details
    }

    fn run(&self, arb: &Arborist, event: &str, options: ReifyOptions) -> Result<(), Error> {
        let mut opts = arb.script_options(&self.path, event);
        // A bin invoked by a store package runs at its own real path.
        // Expose the caller's sibling dependencies first (npm/cli #9549).
        if arb.linked && !self.link && self.path.starts_with(arb.path.join("node_modules/.store")) {
            let modules = modpkg_bin_links::get_node_modules(&self.path).map_err(io_error)?;
            let mut node_path = std::path::absolute(modules)
                .map_err(io_error)?
                .to_string_lossy()
                .into_owned();
            if let Some(existing) = opts
                .env
                .get("NODE_PATH")
                .cloned()
                .or_else(|| std::env::var("NODE_PATH").ok())
                .filter(|s| !s.is_empty())
            {
                node_path.push(if cfg!(windows) { ';' } else { ':' });
                node_path.push_str(&existing);
            }
            opts.env.insert("NODE_PATH".into(), node_path);
        }
        for (key, flag) in [
            ("dev", self.flags.dev),
            ("optional", self.flags.optional),
            ("peer", self.flags.peer),
            ("dev_optional", self.flags.dev_optional),
        ] {
            opts.env.insert(
                format!("npm_package_{key}"),
                if flag { "1" } else { "" }.into(),
            );
        }
        for key in ["resolved", "integrity"] {
            if let Some(value) = self.metadata[key].as_str() {
                opts.env.insert(format!("npm_package_{key}"), value.into());
            }
        }
        if options.omit.dev {
            opts.env.insert("NODE_ENV".into(), "production".into());
        }
        let result = run_script_pkg(&opts, &self.manifest).map_err(io_error)?;
        if result.code != 0 {
            return Err(Error::new(
                "ELIFECYCLE",
                format!(
                    "{} {event} exited with {}: {}",
                    self.location,
                    result.code,
                    String::from_utf8_lossy(&result.stderr).trim()
                ),
            ));
        }
        Ok(())
    }
}

impl Tree {
    fn script_decision(&self, task: &Task, policy: &Value) -> Option<bool> {
        if task.metadata["inBundle"] == true || task.flags.extraneous {
            return None;
        }
        let node = self.inventory.get(&task.location)?;
        // npm/cli rebuild.js treats workspace hooks as owner code even
        // under explicit deny or strict policy. Require the real manifest
        // name and exact link selected by the root workspace declaration.
        if task.link
            && task.manifest["name"] == node.name
            && node.target.as_deref().is_some_and(|target| {
                !target.is_empty()
                    && self
                        .root()
                        .and_then(|root| root.edges_out.get(&node.name))
                        .is_some_and(|edge| {
                            edge.kind == crate::EdgeType::Workspace
                                && edge.to.as_deref() == Some(task.location.as_str())
                                && edge.raw_spec.strip_prefix("file:") == Some(target)
                                && self.edge_valid(edge)
                        })
            })
        {
            return Some(true);
        }
        if task.metadata.is_object() && task.metadata.get("resolved").is_none() {
            // An omitted registry URL cannot attest to a version. Require an
            // unambiguous incoming identity and an explicit name-only policy.
            let names = self.registry_package_names(node);
            let [name] = names.as_slice() else {
                return None;
            };
            if node.target.is_some() || task.manifest["name"] != *name {
                return None;
            }
            return crate::install_scripts::omitted_decision(policy, name);
        }
        let resolved = task.metadata["resolved"].as_str()?;
        let identity = crate::script_allowed::version_from_tgz(resolved);
        let registry = !node.edges_in.is_empty()
            && node.edges_in.iter().all(|(from, name)| {
                let edge = &self.inventory.nodes[from].edges_out[name];
                resolve(Some(name), &edge.spec, Path::new(".")).is_ok_and(|spec| {
                    let source = spec.sub_spec.as_deref().unwrap_or(&spec);
                    matches!(source.kind, Kind::Tag | Kind::Range | Kind::Version)
                        && identity.as_ref().is_some_and(|(name, version)| {
                            source.name.as_ref() == Some(name)
                                && task.manifest["name"] == name.as_str()
                                && task.manifest["version"] == *version
                        })
                })
            });
        let decision = is_script_allowed(policy, resolved, registry);
        if task.link && decision != Some(false) {
            if let Some(target) = node
                .target
                .as_deref()
                .filter(|t| !t.is_empty() && !t.starts_with("node_modules/"))
            {
                let key = crate::install_scripts::local_link_key(&task.location, target);
                if let Some(allowed) = policy.get(&key).and_then(Value::as_bool) {
                    return Some(allowed);
                }
            }
        }
        decision
    }

    pub(super) fn build_queues(
        &self,
        arb: &Arborist,
        mut tasks: Vec<Task>,
        options: ReifyOptions,
        policy: &Value,
    ) -> Result<RebuildReport, Error> {
        let policy = arb.script_policy.as_ref().unwrap_or(policy);
        let mut report = RebuildReport::default();
        let mut bins = modpkg_bin_links::BinLinks::default();
        tasks.sort_by(|a, b| {
            (
                a.link,
                a.location.matches("node_modules/").count(),
                &a.location,
            )
                .cmp(&(
                    b.link,
                    b.location.matches("node_modules/").count(),
                    &b.location,
                ))
        });
        let mut reviewed = Vec::new();
        for mut task in tasks {
            if !options.no_bin_links && !(task.link && task.flags.extraneous) {
                expand_bin_directory(&task.path, &mut task.manifest)?;
            }
            let mut run = false;
            if !options.ignore_scripts
                && (["preinstall", "install", "postinstall"]
                    .iter()
                    .any(|event| task.has_script(event))
                    || task.link && task.has_script("prepare"))
            {
                match self.script_decision(&task, policy) {
                    _ if arb.allow_all_scripts => run = true,
                    Some(allowed) => run = allowed,
                    None => {
                        report.unreviewed.push(task.location.clone());
                        report.unreviewed_scripts.push(task.script_details(self));
                    }
                }
            }
            reviewed.push((task, run));
        }
        if options.strict_allow_scripts && !report.unreviewed.is_empty() {
            let mut keys = Vec::new();
            let mut entries = Vec::new();
            for (task, _) in &reviewed {
                if !report.unreviewed.contains(&task.location) {
                    continue;
                }
                let source = crate::script_allowed::PolicySource::from_node(&task.metadata);
                let display = source.trusted_display(&task.manifest);
                let name = display["name"].as_str().unwrap_or(&task.location);
                let version = display["version"].as_str().unwrap_or("");
                if let Some(key) = source.source_key() {
                    let entry = format!("  {name}: {key}");
                    if !keys.contains(&entry) {
                        keys.push(entry)
                    }
                }
                let install = RunOptions::new(&task.path, "install");
                let detail = if script_command(&install, &task.manifest) == Some("node-gyp rebuild")
                {
                    "install: node-gyp rebuild"
                } else {
                    &task.location
                };
                entries.push(format!("{name}@{version} ({detail})"));
            }
            let mut message = format!("Unreviewed scripts: {}", entries.join(", "));
            if !keys.is_empty() {
                message.push_str("\nMatching source policy keys:\n");
                message.push_str(&keys.join("\n"));
            }
            return Err(Error::new("ESTRICTALLOWSCRIPTS", message));
        }
        for link in [false, true] {
            for event in ["preinstall", "prepare", "bin", "install", "postinstall"] {
                if event == "prepare" && !link {
                    continue;
                }
                for (task, run) in &reviewed {
                    if task.link != link {
                        continue;
                    }
                    if event == "bin" {
                        if !(options.no_bin_links || task.link && task.flags.extraneous)
                            && !task.manifest["bin"].is_null()
                        {
                            report.linked.extend(
                                bins.link(&task.path, &task.manifest, false, false, false)
                                    .map_err(io_error)?,
                            );
                        }
                    } else if *run && task.has_script(event) {
                        task.run(arb, event, options)?;
                        report
                            .scripts_run
                            .push((task.location.clone(), event.to_owned()));
                    }
                }
            }
        }
        Ok(report)
    }
}

impl Arborist {
    /// Rebuild selected installed dependencies. Only lockfile metadata can
    /// authorize registry scripts. Installed manifests are never policy input.
    pub fn rebuild(&self, options: ReifyOptions, names: &[String]) -> Result<RebuildReport, Error> {
        self.rebuild_filtered(options, |node, bundled| {
            names.is_empty()
                || !bundled && names.iter().any(|n| n == &node.name || n == &node.location)
        })
    }

    pub fn rebuild_filtered(
        &self,
        options: ReifyOptions,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        self.rebuild_at_prefix(options, false, selected)
    }

    /// A global installation has a node_modules directory but normally lacks
    /// a root package.json. Errors in dependency manifests still propagate.
    pub fn rebuild_global_filtered(
        &self,
        options: ReifyOptions,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        self.rebuild_at_prefix(options, true, selected)
    }

    fn rebuild_at_prefix(
        &self,
        options: ReifyOptions,
        global: bool,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        let root = self.path.canonicalize().map_err(io_error)?;
        let tree = self.load_actual()?;
        let project = tree
            .root()
            .ok_or_else(|| Error::new("ENOENT", "Missing root"))?;
        if let Some(error) = project
            .errors
            .iter()
            .find(|e| !global || e.code != "ENOENT")
        {
            return Err(error.clone());
        }
        let lock = Shrinkwrap::load(&root).ok();
        let flags = tree.calc_dep_flags(Flags::default());
        let mut tasks = Vec::new();
        let bundled = tree.bundled_locations();
        for (location, node) in tree.inventory.iter() {
            if !location.starts_with("node_modules/")
                || !selected(node, bundled.contains(location))
                || flags[location].should_omit(options.omit)
            {
                continue;
            }
            super::reify::validate_parents(location, |key| tree.inventory.get(key).is_some())?;
            let path = root.join(location);
            let parent = path.parent().unwrap();
            if parent.canonicalize().map_err(io_error)? != parent {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            if let Some(error) = node.errors.first() {
                // A bundled directory may have been trimmed after extraction.
                // Without its manifest there are no bins or scripts to rebuild.
                if error.code == "ENOENT"
                    && location.contains("/node_modules/")
                    && bundled.contains(location)
                    && path.symlink_metadata().is_ok_and(|m| m.is_dir())
                {
                    continue;
                }
                return Err(error.clone());
            }
            let mut metadata = Value::Null;
            if let Some(target) = &node.target {
                if !target.is_empty()
                    && !target.starts_with("node_modules/")
                    && project
                        .edges_out
                        .get(&node.name)
                        .is_some_and(|edge| tree.edge_valid(edge))
                {
                    metadata = serde_json::json!({"resolved":format!("file:{target}")});
                }
            } else if let Some(meta) = lock.as_ref().and_then(|lock| lock.packages.get(location)) {
                if meta["version"] == node.package["version"]
                    && meta["link"] != true
                    && meta["integrity"].is_string()
                    && meta["name"].as_str().unwrap_or(&node.name) == node.package_name()
                {
                    metadata = meta.clone();
                }
            }
            tasks.push(Task {
                location: location.into(),
                path,
                manifest: node.package.clone(),
                metadata,
                flags: flags[location],
                link: node.target.is_some(),
            });
        }
        tree.build_queues(self, tasks, options, &project.package["allowScripts"])
    }
}

impl Tree {
    // npm/cli lib/utils/strict-allow-scripts-preflight.js. Only the lock
    // and project supply identities. Disk state can provide script text,
    // never an approval or a replacement identity.
    pub(super) fn preflight_scripts(
        &self,
        arb: &Arborist,
        options: ReifyOptions,
    ) -> Result<(), Error> {
        let policy = &self
            .root()
            .ok_or_else(|| Error::new("EUSAGE", "Missing root"))?
            .package["allowScripts"];
        let policy = arb.script_policy.as_ref().unwrap_or(policy);
        let flags = self.calc_dep_flags(Flags::default());
        let inert = self.inert(options)?;
        let mut unreviewed = Vec::new();
        for (loc, node) in self.inventory.iter() {
            if arb.outside_selection(loc)
                || node.is_top()
                || node.target.is_some()
                || flags[loc].extraneous
                || inert.contains(loc)
                || self.is_archive_member(node)
            {
                continue;
            }
            let path = arb.path.join(loc);
            let task = Task {
                location: loc.into(),
                path: path.clone(),
                manifest: node.package.clone(),
                metadata: node.package.clone(),
                flags: flags[loc],
                link: false,
            };
            if self.script_decision(&task, policy).is_some() {
                continue;
            }
            let safe = super::reify::validate_parents(loc, |_| true).is_ok()
                && path
                    .ancestors()
                    .take_while(|p| *p != arb.path)
                    .all(|p| !p.is_symlink());
            let registry = (!node.edges_in.is_empty()).then(|| {
                node.edges_in.iter().all(|(from, name)| {
                    let edge = &self.inventory.nodes[from].edges_out[name];
                    resolve(Some(name), &edge.spec, Path::new(".")).is_ok_and(|spec| {
                        let target = spec.sub_spec.as_deref().unwrap_or(&spec);
                        matches!(target.kind, Kind::Tag | Kind::Version | Kind::Range)
                    })
                })
            });
            let scripts = crate::install_scripts::get_install_scripts(
                &node.package,
                node.package["resolved"].as_str(),
                registry,
                node.package["hasInstallScript"] == true,
                safe.then_some(path.as_path()),
            )
            .into_iter()
            .map(|(event, cmd)| format!("{event}: {}", cmd.as_str().unwrap_or_default()))
            .collect::<Vec<_>>();
            if !scripts.is_empty() {
                let label = node.version.as_ref().map_or_else(
                    || node.package_name().to_owned(),
                    |v| format!("{}@{v}", node.package_name()),
                );
                unreviewed.push(format!("  {label} ({})", scripts.join("; ")));
            }
        }
        if !unreviewed.is_empty() {
            return Err(Error::new(
                "ESTRICTALLOWSCRIPTS",
                format!(
                    "--strict-allow-scripts: {} package(s) have install scripts not covered by allowScripts:\n{}\nApprove or deny them with mod install-scripts.",
                    unreviewed.len(),
                    unreviewed.join("\n")
                ),
            ));
        }
        Ok(())
    }
}
