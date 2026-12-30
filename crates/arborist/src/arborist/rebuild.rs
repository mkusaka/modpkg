//! The preinstall, bins, install and postinstall queues of lib/arborist/rebuild.js.
mod global_bins;
mod global_owner;
#[cfg(test)]
mod native_policy;
mod sibling;
mod strict_links;
use crate::{
    script_allowed::is_script_allowed, Arborist, Error, Flags, ReifyOptions, Shrinkwrap, Tree,
};
use global_bins::GlobalBins;
use indexmap::IndexSet;
use modpkg_npm_package_arg::{resolve, Kind};
use modpkg_run_script::{run_script_pkg, script_command, RunOptions};
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
};

// npm rebuild accepts a direct registry pin without an integrity field.
// Require both root declarations and the exact canonical tarball identity.
// This never supplies approval: script_decision still applies allowScripts.
fn direct_registry_pin(
    lock: &Shrinkwrap,
    project: &crate::Node,
    node: &crate::Node,
    meta: &Value,
) -> bool {
    let name = node.name.as_str();
    let Some(version) = node.version.as_deref() else {
        return false;
    };
    if lock.version != 3
        || meta.get("integrity").is_some()
        || meta["hasInstallScript"] != true
        || node.location != format!("node_modules/{name}")
        || node.package_name() != name
        || !resolve(Some(name), version, Path::new(".")).is_ok_and(|s| s.kind == Kind::Version)
        || project.package["dependencies"][name] != version
        || !lock
            .packages
            .get("")
            .is_some_and(|root| root["dependencies"][name] == version)
    {
        return false;
    }
    let base = name.rsplit('/').next().unwrap_or(name);
    meta["resolved"] == format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz")
}

#[derive(Debug, Default)]
pub struct RebuildReport {
    pub scripts_run: Vec<(String, String)>,
    /// Direct rebuild diagnostics. Do not serialize script output or commands
    /// by default when the CLI prints its summary.
    pub script_results: Vec<Value>,
    pub run_log: Vec<Value>,
    pub linked: Vec<PathBuf>,
    pub unreviewed: Vec<String>,
    pub unreviewed_scripts: Vec<Value>,
}

type RemovalHook<'a> = dyn Fn(&str, &str) -> Option<String> + 'a;

#[derive(Default)]
struct Dispatch<'a> {
    // Record approved events without invoking a script, linking bins, or
    // reporting a completed lifecycle operation.
    review_events: Option<&'a mut Vec<String>>,
    global: Option<&'a GlobalBins>,
    direct: bool,
    handle_optional: bool,
    after_script: Option<&'a RemovalHook<'a>>,
}

#[derive(Default)]
struct Selection<'a> {
    global_force: Option<bool>,
    owner_paths: &'a [PathBuf],
    skip_bundles: bool,
    removed: &'a [&'a str],
    payloads: &'a [&'a str],
    workspaces: Option<(&'a [&'a str], bool)>,
    handle_optional: bool,
    after_script: Option<&'a RemovalHook<'a>>,
}

// npm/cli 7acc3775 rebuild.js exports dependency flags from node.target.
// Keep the link's own extraneous bit for policy and bin decisions.
pub(super) fn lifecycle_flags(
    node: &crate::Node,
    flags: &indexmap::IndexMap<&str, Flags>,
) -> Flags {
    let own = flags[node.location.as_str()];
    let Some(target) = node.target.as_deref().and_then(|loc| flags.get(loc)) else {
        return own;
    };
    Flags {
        extraneous: own.extraneous,
        ..*target
    }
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

// Review reads the task identity without copying the manifest or lock
// record. Executable tasks continue to own their inputs for the build queue.
struct ScriptReview<'a> {
    location: &'a str,
    manifest: &'a Value,
    metadata: &'a Value,
    flags: Flags,
    link: bool,
}

impl<'a> From<&'a Task> for ScriptReview<'a> {
    fn from(task: &'a Task) -> Self {
        Self {
            location: &task.location,
            manifest: &task.manifest,
            metadata: &task.metadata,
            flags: task.flags,
            link: task.link,
        }
    }
}

impl Task {
    // Check the parent chain from the staging root before removing any
    // package or bin. Lifecycle hooks may have replaced it with a link.
    fn remove_optional(&self, no_bin_links: bool) -> Result<(), Error> {
        for path in self
            .path
            .ancestors()
            .take(self.location.split('/').count())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            match path.symlink_metadata() {
                Ok(meta) if !meta.is_dir() => {
                    return Err(Error::new("EINVALIDLOCATION", &self.location))
                }
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(io_error(err)),
                _ => {}
            }
        }
        if !no_bin_links && !self.manifest["bin"].is_null() {
            for bin in
                modpkg_bin_links::owned_local_paths(&self.path, &self.manifest).map_err(io_error)?
            {
                std::fs::remove_file(bin).map_err(io_error)?;
            }
        }
        if let Err(err) = std::fs::remove_dir_all(&self.path) {
            if err.kind() != io::ErrorKind::NotFound {
                return Err(io_error(err));
            }
        }
        Ok(())
    }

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

    pub(super) fn run(
        &self,
        arb: &Arborist,
        tree: &Tree,
        event: &str,
        options: ReifyOptions,
        mut capture: Option<&mut RebuildReport>,
    ) -> Result<(), Error> {
        // npm runs local link hooks at node.target.path. Keep the logical
        // link path for bin placement and cleanup, but use the member path
        // for npm_package_json and the order of node_modules/.bin in PATH.
        let mut opts = arb.script_options(&self.path, event, &self.manifest);
        let mut local_target = None;
        if self.link {
            if let Some(target) = tree
                .inventory
                .get(&self.location)
                .filter(|node| {
                    tree.is_workspace(node)
                        || self.metadata["resolved"]
                            .as_str()
                            .and_then(|spec| super::local::directory_request("", spec))
                            .is_some_and(|dir| node.target.as_ref() == Some(&dir))
                })
                .and_then(|node| node.target.as_deref())
            {
                let member = arb.path.join(target);
                let actual = self.path.canonicalize().map_err(io_error)?;
                if actual != member.canonicalize().map_err(io_error)? {
                    return Err(Error::new("EINVALIDLOCATION", &self.location));
                }
                opts.path = member;
                local_target = Some(target);
            }
        }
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
        // Unvisited nodes retain every reset bit. npm exposes the
        // overlap only if neither individual flag is set.
        let shared = self.flags.dev_optional && !self.flags.dev && !self.flags.optional;
        for (key, flag) in [
            ("dev", self.flags.dev),
            ("optional", self.flags.optional),
            ("peer", self.flags.peer),
            ("dev_optional", shared),
        ] {
            opts.env.insert(
                format!("npm_package_{key}"),
                if flag { "1" } else { "" }.into(),
            );
        }
        for key in ["resolved", "integrity"] {
            // npm passes null source fields to spawn, overriding any
            // inherited value with the literal string "null". A local
            // link's file: policy key does not describe its target.
            let value = if local_target.is_some() {
                "null"
            } else {
                self.metadata[key].as_str().unwrap_or("null")
            };
            opts.env.insert(format!("npm_package_{key}"), value.into());
        }
        if options.omit.dev {
            opts.env.insert("NODE_ENV".into(), "production".into());
        }
        let command = script_command(&opts, &self.manifest).unwrap_or_default();
        // npm logs node.target.location, while scripts_run retains the
        // logical package slot used by the rebuild queue.
        let location = local_target.unwrap_or(&self.location);
        let identity = capture.as_ref().map(|_| {
            let name = self.manifest["name"].as_str().unwrap_or(&self.location);
            match self.manifest["version"].as_str() {
                Some(version) => format!("{name}@{version}"),
                None => name.to_owned(),
            }
        });
        if let (Some(report), Some(id)) = (capture.as_mut(), &identity) {
            report.run_log.push(serde_json::json!([
                "info", "run", id, event, location, command
            ]));
        }
        let result = run_script_pkg(&opts, &self.manifest).map_err(io_error)?;
        if let (Some(report), Some(id)) = (capture, identity) {
            report.run_log.push(serde_json::json!([
                "info", "run", id, event, {"code":result.code,"signal":result.signal}
            ]));
            if result.code == 0 {
                let mut pkg = self.manifest.clone();
                pkg["_id"] = id.into();
                if event == "install" && command == "node-gyp rebuild" {
                    if !pkg["scripts"].is_object() {
                        pkg["scripts"] = serde_json::json!({});
                    }
                    pkg["scripts"]["install"] = command.into();
                }
                report.script_results.push(serde_json::json!({
                    "pkg":pkg, "event":event, "cmd":command, "code":result.code,
                    "signal":result.signal, "location":location, "inherit":opts.inherit,
                    "stdout":String::from_utf8_lossy(&result.stdout).trim_end_matches(['\r','\n']),
                    "stderr":String::from_utf8_lossy(&result.stderr).trim_end_matches(['\r','\n'])
                }));
            }
        }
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

fn strict_error(arb: &Arborist, entries: &[String], names: &[String]) -> Error {
    let hint = if arb.global_scripts {
        let config = if names.is_empty() {
            String::new()
        } else {
            format!(
                "persist them with `mod config set allow-scripts={} --location=user`, ",
                names.join(",")
            )
        };
        format!("Allow them with `--allow-scripts`, {config}or bypass this check with `--dangerously-allow-all-scripts`.")
    } else {
        "Approve them with `mod install-scripts approve`, deny them with `mod install-scripts deny`, or bypass this check with `--dangerously-allow-all-scripts`.".to_owned()
    };
    let count = entries.len();
    let lines = entries.join("\n");
    Error::new(
        "ESTRICTALLOWSCRIPTS",
        format!("--strict-allow-scripts: {count} package(s) have install scripts not covered by allowScripts:\n{lines}\n{hint}"),
    )
}

// Only a registry identity established by the dependency source may appear in
// a suggested shell command. Never interpolate a package's own display name.
fn add_suggestion(names: &mut Vec<String>, source: &crate::script_allowed::PolicySource<'_>) {
    if let Some((name, _)) = source.trusted_identity() {
        if !name.is_empty()
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@/._-".contains(&b))
            && !names.iter().any(|n| n == name)
        {
            names.push(name.to_owned());
        }
    }
}

impl Tree {
    // Never infer a Git source from the installed package's manifest. A
    // validated hidden snapshot and the active direct declaration must
    // agree on the complete commit, install name, and version.
    fn pinned_git_source(&self, node: &crate::Node) -> Option<Value> {
        if node.in_node_modules() != Some("") || node.name != node.package_name() {
            return None;
        }
        let locked = self.original.as_ref()?.packages.get(&node.location)?;
        let url = locked["resolved"].as_str()?;
        let (repo, pin) = url.split_once('#')?;
        let edge = self.root()?.edges_out.get(&node.name)?;
        if modpkg_hosted_git_info::github_lock_remote(repo).is_none()
            || pin.len() != 40
            || !pin.bytes().all(|c| c.is_ascii_hexdigit())
            || edge.raw_spec != url
            || edge.spec != url
            || edge.to.as_deref() != Some(node.location.as_str())
            || locked["inBundle"] == true
            || locked["link"] == true
            || locked["version"].as_str()? != node.version.as_deref()?
            || node.package["resolved"] != url
        {
            return None;
        }
        Some(serde_json::json!({"resolved":url}))
    }

    fn script_decision(
        &self,
        task: &ScriptReview<'_>,
        policy: &Value,
        global: bool,
    ) -> Option<bool> {
        if task.metadata["inBundle"] == true || task.flags.extraneous {
            return None;
        }
        let node = self.inventory.get(task.location)?;
        // npm/cli rebuild.js treats workspace hooks as owner code even
        // under explicit deny or strict policy. Require the real manifest
        // name and exact link selected by the root workspace declaration.
        if !global
            && task.link
            && task.manifest["name"] == node.name
            && node.target.as_deref().is_some_and(|target| {
                !target.is_empty()
                    && self
                        .root()
                        .and_then(|root| root.edges_out.get(&node.name))
                        .is_some_and(|edge| {
                            edge.kind == crate::EdgeType::Workspace
                                && edge.to.as_deref() == Some(task.location)
                                && edge.raw_spec.strip_prefix("file:") == Some(target)
                                && self.edge_valid(edge)
                        })
            })
        {
            return Some(true);
        }
        if task.metadata.is_null() && !task.link {
            // A lockless installation has no authenticated source. Honor a
            // name-only refusal without ever granting execution from it.
            if node.package_name() == node.name
                && crate::install_scripts::omitted_decision(policy, &node.name) == Some(false)
            {
                return Some(false);
            }
            return None;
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
                let key = crate::install_scripts::local_link_key(task.location, target);
                if let Some(allowed) = policy.get(&key).and_then(Value::as_bool) {
                    return Some(allowed);
                }
            }
        }
        decision
    }

    // A positive review can acknowledge a lockless registry request by
    // name. It cannot turn that name into an authenticated execution grant.
    fn reviewed(&self, task: &ScriptReview<'_>, policy: &Value, global: bool) -> bool {
        if self.script_decision(task, policy, global).is_some() {
            return true;
        }
        if task.link || task.flags.extraneous || task.metadata.get("resolved").is_some() {
            return false;
        }
        let Some(node) = self.inventory.get(task.location) else {
            return false;
        };
        let names = self.registry_package_names(node);
        let [name] = names.as_slice() else {
            return false;
        };
        node.package_name() == name
            && crate::install_scripts::omitted_decision(policy, name).is_some()
    }

    // An unreadable manifest cannot authorize a build. For known registry
    // nodes, preserve strict native review and its normal diagnostics while
    // the caller rolls back the failed extraction.
    pub(super) fn native_review_error(
        &self,
        arb: &Arborist,
        node: &crate::Node,
        path: &Path,
    ) -> Option<Error> {
        self.review_native_install(arb, node, path).err()
    }

    fn review_native_install(
        &self,
        arb: &Arborist,
        node: &crate::Node,
        path: &Path,
    ) -> Result<Vec<String>, Error> {
        let meta = &node.package;
        let Some((name, version)) = meta["resolved"]
            .as_str()
            .and_then(crate::script_allowed::version_from_tgz)
        else {
            return Ok(Vec::new());
        };
        if node.registry_names.as_slice() != [name.as_str()]
            || node.package_name() != name
            || node.version.as_deref() != Some(version)
            || meta["gypfile"] == false
            || !path
                .join("binding.gyp")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        {
            return Ok(Vec::new());
        }
        // No executable script, bin, or directory declaration can come from
        // this payload. Only infer a native install from the regular file.
        let task = Task {
            location: node.location.clone(),
            path: path.to_owned(),
            manifest: serde_json::json!({"name":name,"version":version}),
            metadata: meta.clone(),
            flags: Flags::default(),
            link: false,
        };
        let root = self
            .root()
            .ok_or_else(|| Error::new("ENOENT", "Missing root"))?;
        let options = ReifyOptions {
            strict_allow_scripts: true,
            no_bin_links: true,
            ..Default::default()
        };
        let mut events = Vec::new();
        let dispatch = Dispatch {
            review_events: Some(&mut events),
            ..Default::default()
        };
        self.run_build_queues(
            arb,
            vec![task],
            options,
            &root.package["allowScripts"],
            None,
            dispatch,
        )?;
        Ok(events)
    }

    pub(super) fn build_queues(
        &self,
        arb: &Arborist,
        tasks: Vec<Task>,
        options: ReifyOptions,
        policy: &Value,
    ) -> Result<RebuildReport, Error> {
        self.build_install_queues(arb, tasks, options, policy, None)
    }

    // npm only handles optional failures while installing. A direct rebuild
    // has no staged transaction and must never delete installed packages.
    pub(super) fn build_install_queues(
        &self,
        arb: &Arborist,
        tasks: Vec<Task>,
        options: ReifyOptions,
        policy: &Value,
        cleanup: Option<(&mut IndexSet<String>, &mut Value)>,
    ) -> Result<RebuildReport, Error> {
        self.run_build_queues(arb, tasks, options, policy, cleanup, Dispatch::default())
    }

    fn run_build_queues(
        &self,
        arb: &Arborist,
        mut tasks: Vec<Task>,
        options: ReifyOptions,
        policy: &Value,
        cleanup: Option<(&mut IndexSet<String>, &mut Value)>,
        mut dispatch: Dispatch<'_>,
    ) -> Result<RebuildReport, Error> {
        // npm skips rebuild entirely when neither scripts nor bins are enabled.
        if options.ignore_scripts && options.no_bin_links {
            return Ok(RebuildReport::default());
        }
        let build = if dispatch.review_events.is_some() {
            None
        } else {
            crate::timing::start("build")
        };
        let global = dispatch.global;
        let mut failed = IndexSet::new();
        let policy = arb.script_policy.as_ref().unwrap_or(policy);
        let mut report = RebuildReport::default();
        let mut bins = modpkg_bin_links::BinLinks::default();
        // npm sorts dependencies and links separately, then by depth and
        // English path. The first provider of a shared bin wins.
        tasks.sort_by(|a, b| {
            let depth = |task: &Task| super::deps_queue::queue_depth(&task.location);
            a.link
                .cmp(&b.link)
                .then_with(|| depth(a).cmp(&depth(b)))
                .then_with(|| super::deps_queue::compare_paths(&a.location, &b.location))
        });
        // Native rebuild reviews dependencies and links in one queue before
        // executing either group. Report that shared review only once.
        let child = |name| build.as_ref().and_then(|_| crate::timing::start(name));
        let mut deps = child("build:deps");
        let queue = child("build:queue");
        let mut reviewed = Vec::new();
        for mut task in tasks {
            // npm's build queue checks node.target.package.gypfile. During
            // registry installs that is the ideal metadata, even when the
            // extracted manifest disagrees. Review and run the same command.
            if !dispatch.direct
                && !options.ignore_scripts
                && !task.link
                && task.metadata["inBundle"] != true
                && (task.manifest["gypfile"] == false || task.metadata["gypfile"] == false)
                && self
                    .inventory
                    .get(&task.location)
                    .is_some_and(|node| !node.registry_names.is_empty())
            {
                task.manifest["gypfile"] = task.metadata["gypfile"].clone();
            }
            let top = global.and_then(|bins| bins.top(self, &task));
            if !(options.no_bin_links
                || task.location.is_empty()
                || task.link && task.flags.extraneous && top.is_none())
            {
                expand_bin_directory(&task.path, &mut task.manifest)?;
                if let Some((bins, path)) = global.zip(top.as_ref()) {
                    bins.check(path, &task)?;
                }
            }
            let mut run = false;
            if !options.ignore_scripts
                && (["preinstall", "install", "postinstall"]
                    .iter()
                    .any(|event| task.has_script(event))
                    || task.link && task.has_script("prepare"))
            {
                // Archive payloads cannot be reviewed independently. Strict
                // mode excludes them too, but the explicit bypass still wins.
                let bundled = task.metadata["inBundle"] == true
                    && (dispatch.direct
                        || self
                            .inventory
                            .get(&task.location)
                            .is_some_and(|node| self.is_archive_member(node)));
                if arb.allow_all_scripts {
                    run = true;
                } else if !bundled {
                    let identity = ScriptReview::from(&task);
                    let decision = self.script_decision(&identity, policy, global.is_some());
                    run = decision == Some(true);
                    let review = arb
                        .strict_review_policy
                        .as_ref()
                        .filter(|_| options.strict_allow_scripts);
                    let reviewed = review.map_or_else(
                        || decision.is_some(),
                        |policy| self.reviewed(&identity, policy, global.is_some()),
                    );
                    if !reviewed {
                        report.unreviewed.push(task.location.clone());
                        report.unreviewed_scripts.push(task.script_details(self));
                    }
                }
            }
            reviewed.push((task, run, top));
        }
        if options.strict_allow_scripts && !report.unreviewed.is_empty() {
            let mut keys = Vec::new();
            let mut names = Vec::new();
            let mut entries = Vec::new();
            for (task, _, _) in &reviewed {
                if !report.unreviewed.contains(&task.location) {
                    continue;
                }
                let source = crate::script_allowed::PolicySource::from_node(&task.metadata);
                let display = source.trusted_display(&task.manifest);
                let node = self.inventory.get(&task.location);
                let target = node.and_then(|node| node.target.as_deref());
                let unnamed = target.filter(|_| node.is_some_and(|node| node.unnamed_local));
                let name = unnamed
                    .or_else(|| display["name"].as_str())
                    .unwrap_or(&task.location);
                let version = display["version"].as_str().unwrap_or("");
                if let Some(mut key) = source.source_key() {
                    if let Some(target) = target.filter(|target| !target.is_empty()) {
                        let relative = format!("file:./{target}");
                        let policy = serde_json::json!({(relative.clone()):true});
                        if source.decision(&policy) == Some(true) {
                            key = relative;
                        }
                    }
                    let entry = format!("  {name}: {key}");
                    if !keys.contains(&entry) {
                        keys.push(entry)
                    }
                }
                add_suggestion(&mut names, &source);
                let details = task.script_details(self);
                let scripts = details["scripts"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, body)| format!("{key}: {}", body.as_str().unwrap_or_default()))
                    .collect::<Vec<_>>()
                    .join("; ");
                let label = if version.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name}@{version}")
                };
                let location = if task.link {
                    format!(" [{}]", task.location)
                } else {
                    String::new()
                };
                entries.push(format!("  {label} ({scripts}){location}"));
            }
            let mut message = strict_error(arb, &entries, &names).message;
            if !keys.is_empty() {
                message.push_str("\nMatching source policy keys:\n");
                message.push_str(&keys.join("\n"));
            }
            return Err(Error::new("ESTRICTALLOWSCRIPTS", message));
        }
        drop(queue);
        for link in [false, true] {
            let _group = if !link {
                deps.take()
            } else if reviewed.last().is_some_and(|(task, _, _)| task.link) {
                child("build:links")
            } else {
                break;
            };
            for (event, phase) in [
                ("preinstall", "build:run:preinstall"),
                ("prepare", "build:run:prepare"),
                ("bin", "build:link"),
                ("install", "build:run:install"),
                ("postinstall", "build:run:postinstall"),
            ] {
                if event == "prepare" && !link {
                    continue;
                }
                // Only nonempty event queues produce timing events.
                let mut batch = None;
                let mut begin = |location: &str| {
                    build.as_ref()?;
                    if batch.is_none() {
                        batch = crate::timing::start(phase);
                    }
                    crate::timing::start_node(phase, location)
                };
                for (task, run, top) in &reviewed {
                    if task.link != link
                        || failed.contains(&task.location)
                        || task.link
                            && !failed.is_empty()
                            && self
                                .inventory
                                .get(&task.location)
                                .and_then(|node| node.target.as_deref())
                                .is_some_and(|target| failed.contains(target))
                    {
                        continue;
                    }
                    if event == "bin" {
                        if dispatch.review_events.is_some()
                            || options.no_bin_links
                            || task.location.is_empty()
                            || task.link && task.flags.extraneous && top.is_none()
                            || task.manifest["bin"].is_null()
                        {
                            continue;
                        }
                        let _timer = begin(&task.location);
                        let linked = if let (Some(global), Some(path)) = (global, top) {
                            let force = global.check(path, task)?;
                            bins.link(path, &task.manifest, true, true, force)
                        } else {
                            bins.link(&task.path, &task.manifest, false, false, false)
                        };
                        report.linked.extend(linked.map_err(io_error)?);
                    } else if *run && task.has_script(event) {
                        if let Some(events) = dispatch.review_events.as_deref_mut() {
                            events.push(event.to_owned());
                            continue;
                        }
                        let _timer = begin(if task.link && build.is_some() {
                            self.inventory
                                .get(&task.location)
                                .and_then(|node| node.target.as_deref())
                                .unwrap_or(&task.location)
                        } else {
                            &task.location
                        });
                        let capture = dispatch.direct.then_some(&mut report);
                        if let Err(err) = task.run(arb, self, event, options, capture) {
                            if (cleanup.is_none() && !dispatch.handle_optional)
                                || task.link
                                || !task.flags.optional
                                || err.code != "ELIFECYCLE"
                            {
                                return Err(err);
                            }
                            let Some(branch) = self.optional_set(&task.location, &failed) else {
                                return Err(err);
                            };
                            // Do not retire links, shared required packages, or
                            // anything outside the staged installation.
                            if !branch.iter().all(|loc| {
                                reviewed.iter().any(|(candidate, _, _)| {
                                    candidate.location == *loc
                                        && !candidate.link
                                        && candidate.flags.optional
                                })
                            }) {
                                return Err(err);
                            }
                            if dispatch.handle_optional {
                                let paths: Vec<_> = branch
                                    .iter()
                                    .filter_map(|loc| {
                                        reviewed.iter().find(|(t, _, _)| t.location == *loc)
                                    })
                                    .map(|(t, _, _)| &t.path)
                                    .collect();
                                report.run_log.push(serde_json::json!([
                                    "verbose",
                                    "reify",
                                    "failed optional dependency",
                                    task.path
                                ]));
                                report.run_log.push(serde_json::json!([
                                    "silly", "reify", "mark", "deleted", paths
                                ]));
                            }
                            failed.extend(branch);
                            continue;
                        }
                        if let Some(location) = dispatch
                            .after_script
                            .and_then(|hook| hook(&task.location, event))
                        {
                            failed.insert(location);
                        }
                        report
                            .scripts_run
                            .push((task.location.clone(), event.to_owned()));
                    }
                }
            }
        }
        if let Some((removed, hidden)) = cleanup.filter(|_| !failed.is_empty()) {
            // Retire children before parents, including only owned bin links.
            // A script may have modified or replaced its path while running.
            for (task, _, _) in reviewed
                .iter()
                .rev()
                .filter(|(t, _, _)| failed.contains(&t.location))
            {
                task.remove_optional(options.no_bin_links)?;
                if let Some(packages) = hidden["packages"].as_object_mut() {
                    packages.shift_remove(&task.location);
                }
            }
            report.unreviewed_scripts.retain(|details| {
                !details["path"]
                    .as_str()
                    .is_some_and(|path| failed.contains(path))
            });
            removed.extend(failed);
        }
        Ok(report)
    }
}

impl Arborist {
    /// Rebuild selected installed dependencies. Only lockfile metadata can
    /// authorize registry scripts. Installed manifests are never policy input.
    pub fn rebuild(&self, options: ReifyOptions, names: &[String]) -> Result<RebuildReport, Error> {
        self.rebuild_with_bundles(options, names, true)
    }

    /// Disable traversal into a named provider's bundle for rebuildBundle=false.
    pub fn rebuild_with_bundles(
        &self,
        options: ReifyOptions,
        names: &[String],
        rebuild_bundle: bool,
    ) -> Result<RebuildReport, Error> {
        let selection = Selection {
            skip_bundles: !rebuild_bundle,
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, |node, bundled| {
            names.is_empty()
                || !bundled && names.iter().any(|n| n == &node.name || n == &node.location)
        })
    }

    /// Locations use inventory keys. The caller may mark an additional
    /// location after each successful hook. No on-disk removal occurs.
    pub fn rebuild_with_removals(
        &self,
        options: ReifyOptions,
        removed: &[&str],
        handle_optional: bool,
        after_script: impl Fn(&str, &str) -> Option<String>,
    ) -> Result<RebuildReport, Error> {
        let selection = Selection {
            removed,
            handle_optional,
            after_script: Some(&after_script),
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, |_, _| true)
    }

    /// Treat these recorded payload locations and their descendants as
    /// archive members even when the current manifest no longer lists them.
    pub fn rebuild_with_payloads(
        &self,
        options: ReifyOptions,
        payloads: &[&str],
    ) -> Result<RebuildReport, Error> {
        let selection = Selection {
            payloads,
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, |_, _| true)
    }

    pub fn rebuild_filtered(
        &self,
        options: ReifyOptions,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        self.rebuild_at_prefix(options, Selection::default(), selected)
    }

    /// Match Arborist's handleOptionalFailure without removing anything
    /// from the live installation. Only the remaining queue is pruned.
    pub fn rebuild_handling_optional(&self, options: ReifyOptions) -> Result<RebuildReport, Error> {
        let selection = Selection {
            handle_optional: true,
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, |_, _| true)
    }

    /// An empty filter slice represents --no-workspaces. Named filters walk
    /// the workspace graph, including hoisted and shared providers.
    pub fn rebuild_workspaces(
        &self,
        options: ReifyOptions,
        names: &[&str],
        include_root: bool,
    ) -> Result<RebuildReport, Error> {
        let selection = Selection {
            workspaces: Some((names, include_root)),
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, |_, _| true)
    }

    /// A global installation has a node_modules directory but normally lacks
    /// a root package.json. Errors in dependency manifests still propagate.
    pub fn rebuild_global_filtered(
        &self,
        options: ReifyOptions,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        self.rebuild_global_filtered_with_force(options, false, selected)
    }

    /// Strict global review may explicitly identify a project's real path
    /// as owner-managed. This only exempts the owner from review, never its
    /// dependencies. External execution and bin mutation remain unsupported.
    pub fn rebuild_global_with_owner_paths(
        &self,
        options: ReifyOptions,
        paths: &[PathBuf],
    ) -> Result<RebuildReport, Error> {
        let selection = Selection {
            global_force: Some(false),
            owner_paths: paths,
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, |_, _| true)
    }

    /// Force applies to the global executable destinations only. It never
    /// changes script permission or the set of selected packages.
    pub fn rebuild_global_filtered_with_force(
        &self,
        options: ReifyOptions,
        force: bool,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        let selection = Selection {
            global_force: Some(force),
            ..Default::default()
        };
        self.rebuild_at_prefix(options, selection, selected)
    }

    // A missing manifest normally prevents rebuilding. The one exception
    // here is an explicitly denied native install, for an unconstrained
    // direct dependency with no manifest, no aliases and no link target.
    // Do not create a task or infer any permission from its directory name.
    fn denied_native(
        &self,
        project: &crate::Node,
        node: &crate::Node,
        path: &Path,
        options: ReifyOptions,
    ) -> bool {
        if self.allow_all_scripts
            || node.target.is_some()
            || node.location != format!("node_modules/{}", node.name)
            || !project.edges_out.get(&node.name).is_some_and(|edge| {
                matches!(edge.kind, crate::EdgeType::Prod | crate::EdgeType::Dev)
                    && edge.raw_spec == "*"
                    && edge.spec == edge.raw_spec
                    && edge.to.as_deref() == Some(node.location.as_str())
            })
        {
            return false;
        }
        let policy = self
            .script_policy
            .as_ref()
            .unwrap_or(&project.package["allowScripts"]);
        let denied = |policy: &Value| {
            crate::install_scripts::omitted_decision(policy, &node.name) == Some(false)
        };
        denied(policy)
            && (!options.strict_allow_scripts
                || self.strict_review_policy.as_ref().is_none_or(denied))
            && path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
            && path
                .join("package.json")
                .symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            && path
                .join("binding.gyp")
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_file())
            && script_command(&RunOptions::new(path, "install"), &node.package)
                == Some("node-gyp rebuild")
    }

    fn rebuild_at_prefix(
        &self,
        options: ReifyOptions,
        selection: Selection<'_>,
        selected: impl Fn(&crate::Node, bool) -> bool,
    ) -> Result<RebuildReport, Error> {
        self.rebuild_from_actual(options, selection, selected, Self::load_actual)
    }

    // npm rebuild consumes the loaded actual tree. Use the same metadata
    // for script review and execution, including inferred native builds.
    fn rebuild_from_actual(
        &self,
        options: ReifyOptions,
        selection: Selection<'_>,
        selected: impl Fn(&crate::Node, bool) -> bool,
        load: impl FnOnce(&Self) -> Result<Tree, Error>,
    ) -> Result<RebuildReport, Error> {
        // npm/cli rebuild.js returns before loading default nodes when
        // both lifecycle hooks and executable links are disabled.
        if options.ignore_scripts && options.no_bin_links {
            return Ok(RebuildReport::default());
        }
        let root = self.path.canonicalize().map_err(io_error)?;
        let global = selection
            .global_force
            .map(|force| GlobalBins::new(&self.path, &root, force))
            .transpose()?;
        let (tree, siblings) = match load(self) {
            Ok(tree) => (tree, Default::default()),
            Err(error)
                if error.code == "EINVALIDLOCATION"
                    && global.is_some()
                    && !selection.owner_paths.is_empty()
                    && options.strict_allow_scripts
                    && !self.allow_all_scripts
                    && !options.ignore_scripts =>
            {
                global_owner::scan(self, &root, selection.owner_paths)?
            }
            Err(error)
                if error.code == "EINVALIDLOCATION"
                    && global.is_none()
                    && selection.workspaces.is_none()
                    && !selection.handle_optional
                    && (self.allow_all_scripts
                        || options.ignore_scripts
                        || options.strict_allow_scripts) =>
            {
                sibling::scan(self, &root).ok_or(error)?
            }
            Err(error) => return Err(error),
        };
        let project = tree
            .root()
            .ok_or_else(|| Error::new("ENOENT", "Missing root"))?;
        if let Some(error) = project
            .errors
            .iter()
            .find(|e| global.is_none() || e.code != "ENOENT")
        {
            return Err(error.clone());
        }
        let lock = Shrinkwrap::load(&root).ok();
        let use_hidden_git = global.is_none()
            && lock.is_none()
            && tree.original.is_some()
            && root
                .join("package-lock.json")
                .symlink_metadata()
                .is_err_and(|err| err.kind() == io::ErrorKind::NotFound);
        let flags = tree.calc_dep_flags(Flags::default());
        let mut tasks = Vec::new();
        let bundled = tree.bundled_locations();
        let removed: IndexSet<_> = selection.removed.iter().copied().collect();
        let payloads: IndexSet<_> = selection.payloads.iter().copied().collect();
        let locations = selection.workspaces.map(|(names, include_root)| {
            if names.is_empty() {
                tree.exclude_workspaces_dependency_set()
            } else {
                tree.workspace_dependency_set(names, include_root, |_, _| {})
            }
        });
        for (location, node) in tree.inventory.iter() {
            if location.is_empty()
                && selection
                    .workspaces
                    .is_some_and(|(names, _)| names.is_empty())
                && self.allow_all_scripts
            {
                tasks.push(Task {
                    location: String::new(),
                    path: root.clone(),
                    manifest: project.package.clone(),
                    metadata: Value::Null,
                    flags: Flags::default(),
                    link: false,
                });
                continue;
            }
            if let Some(allowed) = &locations {
                let owner = node.target.as_deref().unwrap_or(location);
                if !(allowed.contains(location)
                    || allowed.contains(owner) && tree.is_workspace(node))
                {
                    continue;
                }
            }
            let owner = node.target.as_deref().unwrap_or(location);
            // rebuild.js selects installed nodes even if a fresh install
            // would omit them. --omit=dev still controls the script env.
            if removed.contains(location) || removed.contains(owner) {
                continue;
            }
            let in_bundle = bundled.contains(location) || bundled.contains(owner);
            if !selected(node, in_bundle) {
                // Selecting a bundling parent expands only its own physical
                // payload. Never match a payload directly by a claimed name.
                let carrier = in_bundle
                    && !selection.skip_bundles
                    && tree.bundler(location).is_some_and(|parent| {
                        !parent.is_top()
                            && !removed.contains(parent.location.as_str())
                            && selected(parent, bundled.contains(parent.location.as_str()))
                    });
                if !carrier {
                    continue;
                }
            }
            if location.starts_with("node_modules/") {
                super::reify::validate_parents(location, |key| tree.inventory.get(key).is_some())?;
            } else if let Some((member, tail)) = location.split_once("/node_modules/") {
                if global.is_some()
                    || !project.edges_out.values().any(|edge| {
                        edge.workspace() && edge.spec.strip_prefix("file:") == Some(member)
                    })
                {
                    continue;
                }
                super::reify::validate_parents(&format!("node_modules/{tail}"), |key| {
                    tree.inventory.get(&format!("{member}/{key}")).is_some()
                })?;
            } else {
                continue;
            }
            let path = root.join(location);
            let parent = path.parent().unwrap();
            if parent.canonicalize().map_err(io_error)? != parent {
                return Err(Error::new("EINVALIDLOCATION", location));
            }
            if let Some(error) = node.errors.first() {
                if error.code == "ENOENT"
                    && global.is_none()
                    && !in_bundle
                    && self.denied_native(project, node, &path, options)
                {
                    continue;
                }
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
            if let Some(sibling) = siblings.get(location) {
                if global.is_some() {
                    // Exact owner path, nested dependencies already reviewed.
                    continue;
                }
                // External links cannot inherit identity or script approval
                // from a public or hidden lock. In strict mode the linked
                // scripts must participate in review before any task runs.
                tasks.push(Task {
                    location: location.into(),
                    path: sibling.clone(),
                    manifest: node.package.clone(),
                    metadata: Value::Null,
                    flags: lifecycle_flags(node, &flags),
                    link: true,
                });
                continue;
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
                    && (meta["integrity"].is_string()
                        || global.is_none()
                            && lock
                                .as_ref()
                                .is_some_and(|lock| direct_registry_pin(lock, project, node, meta)))
                    && meta["name"].as_str().unwrap_or(&node.name) == node.package_name()
                {
                    metadata = meta.clone();
                }
            }
            if use_hidden_git && node.target.is_none() && !in_bundle {
                metadata = tree.pinned_git_source(node).unwrap_or(Value::Null);
            }
            if in_bundle
                || !payloads.is_empty()
                    && tree
                        .ancestry(owner)
                        .any(|n| payloads.contains(n.location.as_str()))
            {
                metadata["inBundle"] = true.into();
            }
            tasks.push(Task {
                location: location.into(),
                path,
                manifest: node.package.clone(),
                metadata,
                flags: lifecycle_flags(node, &flags),
                link: node.target.is_some(),
            });
        }
        let policy = if global.is_some() {
            &Value::Null
        } else {
            &project.package["allowScripts"]
        };
        let dispatch = Dispatch {
            review_events: None,
            global: global.as_ref(),
            direct: true,
            handle_optional: selection.handle_optional,
            after_script: selection.after_script,
        };
        tree.run_build_queues(self, tasks, options, policy, None, dispatch)
    }
}

impl Tree {
    // A detached target has no registry identity. Derive its source only
    // from a matching direct directory request and the selected link.
    fn direct_link_source(&self, node: &crate::Node) -> Option<String> {
        let location = &node.location;
        if location.is_empty()
            || location.starts_with("../")
            || location.starts_with("node_modules/")
        {
            return None;
        }
        let edge = self.root()?.edges_out.get(&node.name)?;
        let link = self.inventory.get(edge.to.as_deref()?)?;
        if edge.workspace()
            || edge.spec != edge.raw_spec
            || link.target.as_ref() != Some(location)
            || link.location != format!("node_modules/{}", node.name)
        {
            return None;
        }
        let request = resolve(Some(&node.name), &edge.spec, Path::new(".")).ok()?;
        let source = format!("file:{location}");
        if request.kind != Kind::Directory || request.save_spec? != source {
            return None;
        }
        Some(source)
    }

    // npm/cli lib/utils/strict-allow-scripts-preflight.js. Only the lock
    // and project supply identities. Disk state can provide script text,
    // never an approval or a replacement identity.
    pub fn preflight_scripts(&self, arb: &Arborist, options: ReifyOptions) -> Result<(), Error> {
        self.preflight_scripts_with_lstat(arb, options, |path| path.symlink_metadata())
    }

    fn preflight_scripts_with_lstat(
        &self,
        arb: &Arborist,
        options: ReifyOptions,
        lstat: impl FnMut(&Path) -> io::Result<std::fs::Metadata>,
    ) -> Result<(), Error> {
        if !options.strict_allow_scripts || options.ignore_scripts || arb.allow_all_scripts {
            return Ok(());
        }
        strict_links::inspect(self, arb, options, lstat)?;
        let mut unreviewed = Vec::new();
        let mut names = Vec::new();
        let mut keys = Vec::new();
        for (node, scripts) in arb.collect_unreviewed_scripts(Some(self), options, false, true)? {
            let scripts = scripts
                .into_iter()
                .map(|(event, cmd)| format!("{event}: {}", cmd.as_str().unwrap_or_default()))
                .collect::<Vec<_>>();
            add_suggestion(
                &mut names,
                &crate::script_allowed::PolicySource::from_node(&node.package),
            );
            let label = node.version.as_ref().filter(|v| !v.is_empty()).map_or_else(
                || node.package_name().to_owned(),
                |v| format!("{}@{v}", node.package_name()),
            );
            if arb.linked {
                if let Some(resolved) = self.direct_link_source(node) {
                    let metadata = serde_json::json!({"resolved":resolved});
                    let source = crate::script_allowed::PolicySource::from_node(&metadata);
                    let key = format!("file:./{}", node.location);
                    if source.source_key().is_some()
                        && source.decision(&serde_json::json!({(key.clone()):true})) == Some(true)
                    {
                        keys.push(format!("  {}: {key}", node.name));
                    }
                }
            }
            unreviewed.push(format!("  {label} ({})", scripts.join("; ")));
        }
        if !unreviewed.is_empty() {
            let mut error = strict_error(arb, &unreviewed, &names);
            if !keys.is_empty() {
                error.message.push_str("\nMatching source policy keys:\n");
                error.message.push_str(&keys.join("\n"));
            }
            return Err(error);
        }
        Ok(())
    }
}

type ScriptEntry<'a> = (&'a crate::Node, serde_json::Map<String, Value>);

impl Arborist {
    /// npm/cli reify-finish.js reviews the ideal inventory when there
    /// was no physical rebuild. Never execute scripts for this report.
    pub fn preview_script_details(
        &self,
        tree: &Tree,
        options: ReifyOptions,
        lock_only: bool,
    ) -> Result<Vec<Value>, Error> {
        if self.allow_all_scripts || options.ignore_scripts {
            return Ok(Vec::new());
        }
        let entries = self.review_scripts_at(tree, options, true, lock_only)?;
        Ok(entries
            .into_iter()
            .map(|(node, scripts)| {
                let source = crate::script_allowed::PolicySource::from_node(&node.package);
                let mut item = source.trusted_display(&node.package);
                // load-virtual.js fills a missing name from the folder.
                // Keep this display fallback out of script policy checks.
                if item["name"].is_null() && !node.unnamed_local {
                    item["name"] = node.package_name().into();
                }
                item["path"] = node.location.as_str().into();
                item["scripts"] = scripts.into();
                item
            })
            .collect())
    }

    // npm/cli lib/utils/check-allow-scripts.js. Return the original graph
    // node so policy keys never come from a second read of a package file.
    fn collect_unreviewed_scripts<'a>(
        &self,
        tree: Option<&'a Tree>,
        options: ReifyOptions,
        include_when_ignored: bool,
        skip_extraneous: bool,
    ) -> Result<Vec<ScriptEntry<'a>>, Error> {
        let Some(tree) = tree else {
            return Ok(Vec::new());
        };
        if self.allow_all_scripts || options.ignore_scripts && !include_when_ignored {
            return Ok(Vec::new());
        }
        self.review_scripts_at(tree, options, skip_extraneous, true)
    }

    fn review_scripts_at<'a>(
        &self,
        tree: &'a Tree,
        mut options: ReifyOptions,
        skip_extraneous: bool,
        before_diff: bool,
    ) -> Result<Vec<ScriptEntry<'a>>, Error> {
        let project = tree
            .root()
            .ok_or_else(|| Error::new("EUSAGE", "Missing root"))?;
        let policy = &project.package["allowScripts"];
        let policy = self.script_policy.as_ref().unwrap_or(policy);
        let flags = tree.calc_dep_flags(Flags::default());
        // Reviewing policy needs the same platform and engine decisions,
        // but only the install validation pass emits non-fatal warnings.
        if let Some(policy) = &mut options.dependency_engines {
            policy.warn = None;
        }
        // npm/cli checks the ideal tree before diff.js marks omitted
        // packages inert. Lock-only skips that diff, but failed optional
        // dependencies are already inert at both review points.
        let inert = if before_diff {
            tree.checked_inert(options, &flags, super::reify::InertPhase::BeforeDiff)?
        } else {
            tree.inert_with_flags(options, &flags)?
        };
        let mut unreviewed = Vec::new();
        let targets: std::collections::HashSet<_> = tree
            .inventory
            .iter()
            .filter_map(|(_, node)| node.target.as_deref())
            .collect();
        let workspaces = super::workspace_modules::workspace_paths(project);
        for (loc, node) in tree.inventory.iter() {
            // An incoming link keeps a detached non-workspace target relevant.
            // Workspace targets and the links themselves are owner-managed.
            let linked_target =
                !loc.is_empty() && targets.contains(loc) && !workspaces.contains(loc);
            // npm/cli strict preflight and lock-only reporting inspect the
            // whole ideal tree. Workspace filtering belongs to the diff.
            if (!before_diff && self.outside_selection(loc))
                || loc.is_empty()
                || workspaces.contains(loc)
                || (skip_extraneous && flags[loc].extraneous && !linked_target)
                || node.target.is_some()
                || inert.contains(loc)
                || tree.is_archive_member(node)
            {
                continue;
            }
            let task = ScriptReview {
                location: loc,
                manifest: &node.package,
                metadata: &node.package,
                flags: flags[loc],
                link: false,
            };
            let review = self
                .strict_review_policy
                .as_ref()
                .filter(|_| options.strict_allow_scripts);
            if self.linked
                && linked_target
                && tree.direct_link_source(node).is_some_and(|source| {
                    is_script_allowed(review.unwrap_or(policy), &source, false).is_some()
                })
            {
                continue;
            }
            // External targets have no registry identity. Match the same
            // project-relative source used by the linked publication step.
            // A decision in either direction satisfies strict review.
            if linked_target
                && loc.starts_with("../")
                && project
                    .directories()
                    .is_some_and(|dirs| dirs.allows_location(&self.path, loc))
                && crate::script_allowed::is_script_allowed(
                    review.unwrap_or(policy),
                    &format!("file:{loc}"),
                    false,
                )
                .is_some()
            {
                continue;
            }
            if review.map_or_else(
                || tree.script_decision(&task, policy, false).is_some(),
                |policy| tree.reviewed(&task, policy, false),
            ) {
                continue;
            }
            let path = self.path.join(loc);
            let safe = super::reify::validate_parents(loc, |_| true).is_ok()
                && path
                    .ancestors()
                    .take_while(|p| *p != self.path)
                    .all(|p| !p.is_symlink());
            let registry = if linked_target && loc.starts_with("../") {
                Some(false)
            } else {
                (!node.edges_in.is_empty()).then(|| {
                    node.edges_in.iter().all(|(from, name)| {
                        let edge = &tree.inventory.nodes[from].edges_out[name];
                        resolve(Some(name), &edge.spec, Path::new(".")).is_ok_and(|spec| {
                            let target = spec.sub_spec.as_deref().unwrap_or(&spec);
                            matches!(target.kind, Kind::Tag | Kind::Version | Kind::Range)
                        })
                    })
                })
            };
            let scripts = crate::install_scripts::get_install_scripts(
                &node.package,
                node.package["resolved"].as_str(),
                registry,
                node.package["hasInstallScript"] == true,
                safe.then_some(path.as_path()),
            );
            if !scripts.is_empty() {
                unreviewed.push((node, scripts));
            }
        }
        Ok(unreviewed)
    }
}

#[cfg(test)]
mod preflight;
