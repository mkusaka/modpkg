pub(crate) mod archive_links;
mod bundles;
pub mod isolated_reifier;
mod load_peer_set;
mod omitted_bundle;
mod rebuild;
mod workspace_deps;
mod workspace_modules;
pub use rebuild::RebuildReport;
mod actual_snapshot;
pub use actual_snapshot::ActualSnapshot;
mod audit;
mod build_ideal_tree;
pub use build_ideal_tree::IdealPreview;
mod dedupe;
mod deps_queue;
mod ideal_requests;
pub use ideal_requests::IdealProject;
mod inflate;
mod load_actual;
mod load_virtual;
pub(crate) mod local;
mod lockfile_string;
mod prune;
pub use prune::PruneSnapshot;
mod reify;
mod save_ideal_tree;

use crate::{Inventory, Node};
use std::path::{Path, PathBuf};

type Overlays = std::collections::BTreeMap<String, (serde_json::Value, serde_json::Value)>;

/// Ancestor traversal policy used when placing a new dependency. Valid
/// existing lockfile entries remain authoritative under every strategy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InstallStrategy {
    #[default]
    Hoisted,
    Nested,
    Shallow,
    Linked,
}

impl std::str::FromStr for InstallStrategy {
    type Err = crate::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "hoisted" => Ok(Self::Hoisted),
            "nested" => Ok(Self::Nested),
            "shallow" => Ok(Self::Shallow),
            "linked" => Ok(Self::Linked),
            _ => Err(crate::Error::new(
                "EUSAGE",
                format!("Unknown install strategy: {s}"),
            )),
        }
    }
}

type RootScriptDiagnostic = fn(&modpkg_run_script::RunOptions, &serde_json::Value) -> String;

type RootScriptListener = dyn FnMut(&modpkg_run_script::RunOptions, &serde_json::Value) + Send;
struct RootScriptNotices(std::sync::Mutex<Box<RootScriptListener>>);

impl std::fmt::Debug for RootScriptNotices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A listener can retain command text for duplicate suppression.
        f.write_str("RootScriptNotices")
    }
}

#[derive(Debug)]
pub struct Arborist {
    pub(crate) checkpoint: Option<crate::signal_handling::Checkpoint>,
    script_env: std::collections::BTreeMap<String, String>,
    script_user_agent: Option<fn() -> Option<&'static str>>,
    script_shell: Option<PathBuf>,
    foreground_scripts: bool,
    rebuild_sibling: Option<PathBuf>,
    clean_before_scripts: bool,
    missing_root_shell: Option<fn(&Path, &Path) -> String>,
    root_script_diagnostic: Option<RootScriptDiagnostic>,
    root_script_notices: Option<RootScriptNotices>,
    rebuild_linked_owner: bool,
    cache_only_retired_registry: bool,
    retained_links: Vec<Node>,
    allow_all_scripts: bool,
    rebuild_bundle: bool,
    global_scripts: bool,
    global_install: bool,
    // Only qualifies an already omitted, unscoped registry name; never used for I/O.
    frozen_omission_registry: Option<String>,
    script_policy: Option<serde_json::Value>,
    strict_review_policy: Option<serde_json::Value>,
    install_links: bool,
    directories: Option<std::sync::Arc<local::Directories>>,
    allow_root_directories: bool,
    locked_directories: Option<std::collections::HashMap<String, String>>,
    install_strategy: InstallStrategy,
    lockfile_version: Option<u64>,
    registry: Option<url::Url>,
    replace_registry_host: Option<String>,
    linked: bool,
    prefer_dedupe: bool,
    pub path: PathBuf,
    pub(crate) allow_unused_patches: bool,
    pub(crate) patch_policy: Option<crate::patched_dependencies::PatchPolicy>,
    pub(crate) removals: std::collections::HashSet<String>,
    save: bool,
    include_workspace_root: bool,
    legacy_peer_deps: bool,
    strict_peer_deps: bool,
    force_peer_deps: bool,
    named_update: bool,
    yarn_hints: bool,
    legacy_warnings: Option<inflate::Warnings>,
    frozen_locations: Option<std::collections::HashSet<String>>,
    pub(crate) extension_run: Option<Box<crate::npm_extension::Run>>,
    overlays: Overlays,
}

impl Default for Arborist {
    fn default() -> Self {
        Self::new(std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }
}

impl Arborist {
    /// Supply the resolved CLI policy for preflight and rebuild without
    /// persisting environment or npmrc values in the project or its lock.
    pub fn with_script_policy(mut self, policy: serde_json::Value) -> Self {
        self.script_policy = Some(policy);
        self
    }

    /// Use a separate policy for strict review, as in strictAllowScriptsPolicy.
    /// This policy can never authorize or veto script execution.
    pub fn with_strict_script_review_policy(mut self, policy: serde_json::Value) -> Self {
        self.strict_review_policy = (!policy.is_null()).then_some(policy);
        self
    }

    pub fn script_policy(&self) -> Option<&serde_json::Value> {
        self.script_policy.as_ref()
    }

    /// CLI clean installs expose an empty tree to lifecycle scripts. Keep
    /// the library default transactional for callers managing their own tree.
    pub fn with_clean_before_scripts(mut self) -> Self {
        self.clean_before_scripts = true;
        self
    }

    /// Use global remediation when no project manifest owns the policy.
    pub fn with_global_scripts(mut self) -> Self {
        self.global_scripts = true;
        self
    }

    /// Only an explicit command-line decision can enable this bypass.
    pub fn with_allow_all_scripts(mut self, enabled: bool) -> Self {
        self.allow_all_scripts = enabled;
        self
    }

    /// Include archive members in install-time bin and script queues.
    pub fn with_rebuild_bundle(mut self, enabled: bool) -> Self {
        self.rebuild_bundle = enabled;
        self
    }

    /// Apply explicit updates to the root as well as edited workspaces.
    pub fn with_workspace_root(mut self, include: bool) -> Self {
        self.include_workspace_root = include;
        self
    }

    /// Restrict extraction to an already resolved workspace closure. Keep
    /// the complete lock for validation, dependency flags and cleanup.
    pub fn with_frozen_locations(mut self, selected: std::collections::HashSet<String>) -> Self {
        self.frozen_locations = Some(selected);
        self
    }

    pub fn outside_selection(&self, location: &str) -> bool {
        !location.is_empty()
            && self
                .frozen_locations
                .as_ref()
                .is_some_and(|paths| !paths.contains(location))
    }

    /// The CLI opts in to foreground owner signal propagation and sanitized
    /// command diagnostics. Never propagate signals to an embedding process
    /// or include commands in default library or dependency errors.
    pub fn with_cli_root_scripts(mut self, render: RootScriptDiagnostic) -> Self {
        self.root_script_diagnostic = Some(render);
        self
    }

    /// Render a missing executable only for foreground project hooks with
    /// an explicit CLI shell. The default diagnostic omits shell paths.
    pub fn with_missing_root_shell(mut self, render: fn(&Path, &Path) -> String) -> Self {
        self.missing_root_shell = Some(render);
        self
    }

    /// Observe only foreground owner hooks. Library users have no listener
    /// by default, and dependency commands never pass through this callback.
    pub fn with_root_script_notices(
        mut self,
        listener: impl FnMut(&modpkg_run_script::RunOptions, &serde_json::Value) + Send + 'static,
    ) -> Self {
        self.root_script_notices =
            Some(RootScriptNotices(std::sync::Mutex::new(Box::new(listener))));
        self
    }

    /// Install schedules its project hooks outside reify, but npm's linked
    /// strategy can also queue the synthetic root as a dependency. This
    /// does not grant script permission or override ignore-scripts.
    pub fn with_linked_owner_rebuild(mut self) -> Self {
        self.rebuild_linked_owner = true;
        self
    }

    /// Permit a verified, no-network lookup for a retired ordinary registry
    /// leaf whose sole source was a valid root dev edge in the prior lock.
    /// Only enable this when the verifier cannot fetch or repair missing content.
    pub fn with_cache_only_retired_registry(mut self, enabled: bool) -> Self {
        self.cache_only_retired_registry = enabled;
        self
    }

    /// npm passes command-level lifecycle settings to the rebuild queues.
    /// Per-package environment values take precedence at spawn time.
    pub fn with_script_options(
        mut self,
        env: std::collections::BTreeMap<String, String>,
        shell: Option<PathBuf>,
        foreground: bool,
    ) -> Self {
        self.script_env = env;
        self.script_shell = shell;
        self.foreground_scripts = foreground;
        self
    }

    /// Resolve the CLI runtime only if a lifecycle command will run.
    pub fn with_script_user_agent(mut self, resolve: fn() -> Option<&'static str>) -> Self {
        self.script_user_agent = Some(resolve);
        self
    }

    fn script_options(
        &self,
        path: &Path,
        event: &str,
        package: &serde_json::Value,
    ) -> modpkg_run_script::RunOptions {
        let mut options = modpkg_run_script::RunOptions::new(path, event);
        options.env.clone_from(&self.script_env);
        if let Some(value) = self
            .script_user_agent
            .filter(|_| modpkg_run_script::script_command(&options, package).is_some())
            .and_then(|resolve| resolve())
        {
            options
                .env
                .entry("npm_config_user_agent".into())
                .or_insert_with(|| value.to_owned());
        }
        options.script_shell.clone_from(&self.script_shell);
        options.inherit = self.foreground_scripts;
        options
    }

    /// npm update refreshes all requests for the named packages but does
    /// not force their replacement as an explicit npm install would.
    pub fn with_named_update(mut self, enabled: bool) -> Self {
        self.named_update = enabled;
        self
    }

    /// Allow a companion v1 lock to suggest registry pins for missing requests.
    pub fn with_yarn_hints(mut self, enabled: bool) -> Self {
        self.yarn_hints = enabled;
        self
    }

    pub fn with_prefer_dedupe(mut self, enabled: bool) -> Self {
        self.prefer_dedupe = enabled;
        self
    }

    /// Copy local directories instead of linking them. With explicit
    /// directory authorization, npm keeps project-internal dependencies
    /// linked. Workspaces are always links.
    pub fn with_install_links(mut self, enabled: bool) -> Self {
        self.install_links = enabled;
        self
    }

    pub fn with_install_strategy(mut self, strategy: InstallStrategy) -> Self {
        // Linked installation keeps the ordinary hoisted ideal tree and lock.
        self.linked = strategy == InstallStrategy::Linked;
        self.install_strategy = if self.linked {
            InstallStrategy::Hoisted
        } else {
            strategy
        };
        self
    }

    /// Model npm's save option for non-mutating ideal-tree builds. Explicit
    /// add, remove and update requests still check invalid optional peers.
    pub fn with_save(mut self, save: bool) -> Self {
        self.save = save;
        self
    }

    /// Reject transitive conflicts that npm would otherwise resolve with a warning.
    pub fn with_strict_peer_deps(mut self, enabled: bool) -> Self {
        self.strict_peer_deps = enabled;
        self
    }

    /// Honor a project provider over an incompatible peer request from
    /// another direct dependency. The conflict stays visible to diagnostics.
    pub fn with_force_peer_deps(mut self, enabled: bool) -> Self {
        self.force_peer_deps = enabled;
        self
    }

    /// Ignore peer edges when building a tree, without modifying the manifest.
    pub fn with_legacy_peer_deps(mut self, enabled: bool) -> Self {
        self.legacy_peer_deps = enabled;
        self
    }

    pub fn new(path: impl AsRef<Path>) -> Self {
        let _ctor = crate::timing::start("arborist:ctor");
        Self {
            path: path.as_ref().to_owned(),
            script_env: Default::default(),
            script_user_agent: None,
            script_shell: None,
            checkpoint: None,
            foreground_scripts: false,
            rebuild_sibling: None,
            clean_before_scripts: false,
            missing_root_shell: None,
            root_script_diagnostic: None,
            root_script_notices: None,
            rebuild_linked_owner: false,
            cache_only_retired_registry: false,
            retained_links: Vec::new(),
            allow_all_scripts: false,
            rebuild_bundle: true,
            global_scripts: false,
            global_install: false,
            frozen_omission_registry: None,
            script_policy: None,
            strict_review_policy: None,
            install_links: false,
            directories: None,
            allow_root_directories: false,
            locked_directories: None,
            install_strategy: InstallStrategy::default(),
            lockfile_version: None,
            registry: None,
            replace_registry_host: None,
            linked: false,
            prefer_dedupe: false,
            allow_unused_patches: false,
            patch_policy: None,
            removals: Default::default(),
            frozen_locations: None,
            save: true,
            include_workspace_root: false,
            legacy_peer_deps: false,
            strict_peer_deps: false,
            force_peer_deps: false,
            named_update: false,
            yarn_hints: true,
            legacy_warnings: None,
            extension_run: None,
            overlays: Overlays::new(),
        }
    }
}

#[derive(Debug)]
pub struct Tree {
    /// Names explicitly added or removed while initializing the project from disk.
    pub explicit_requests: indexmap::IndexSet<String>,
    pub unreviewed_scripts: Vec<serde_json::Value>,
    pub patch_recovery: Option<Box<crate::patched_dependencies::PatchRecovery>>,
    peer_replacements: Vec<crate::Edge>,
    // Flag-only requirements from fresh hoisted placement, before archive
    // members shadow registry providers. Never reconstructed from a lock.
    pub(crate) pre_bundle_providers: std::collections::HashMap<String, Vec<String>>,
    trust_optional_peers: bool,
    pub(crate) legacy_peer_deps: bool,
    overlays: Overlays,
    pub(crate) original: Option<std::sync::Arc<crate::Shrinkwrap>>,
    pub(crate) unsaved_header: Option<[Option<String>; 2]>,
    // Per invocation, never loaded from a manifest, public lock or cache.
    pub(crate) optional_save_requests: std::collections::BTreeMap<String, Vec<String>>,
    pub inventory: Inventory,
}

impl Tree {
    /// Resolve filters in request order, distinguishing an absent map from
    /// a missing name or a detached target. Return the targets, not links.
    pub fn workspace_nodes(
        &self,
        owner: &Node,
        filters: &[&str],
        mut warn: impl FnMut(&str, &str),
    ) -> Vec<&Node> {
        let Some(members) = owner.workspaces(Path::new("")) else {
            warn("workspaces", "filter set, but no workspaces present");
            return Vec::new();
        };
        let mut nodes = Vec::new();
        for &name in filters {
            let Some(path) = members.get(name) else {
                warn(
                    "workspaces",
                    &format!("{name} in filter set, but not in workspaces"),
                );
                continue;
            };
            let location = path.to_string_lossy().replace('\\', "/");
            if let Some(node) = self.inventory.get(&location) {
                nodes.push(node);
            } else {
                warn(
                    "workspaces",
                    &format!("{name} in filter set, but no workspace folder present"),
                );
            }
        }
        nodes
    }

    pub(crate) fn from_inventory(inventory: Inventory, legacy_peer_deps: bool) -> Self {
        Self {
            explicit_requests: Default::default(),
            unreviewed_scripts: Vec::new(),
            patch_recovery: None,
            peer_replacements: Vec::new(),
            pre_bundle_providers: Default::default(),
            trust_optional_peers: false,
            legacy_peer_deps,
            overlays: Default::default(),
            inventory,
            original: None,
            unsaved_header: None,
            optional_save_requests: Default::default(),
        }
    }

    /// Mark a dependency explicitly saved as optional by this invocation.
    /// Ordinary installs and a subsequently loaded frozen graph have no marks.
    pub fn record_optional_save_request(&mut self, owner: String, name: String) {
        if !owner.is_empty()
            && !self.root().is_some_and(|root| {
                root.edges_out.values().any(|edge| {
                    edge.workspace() && edge.raw_spec.strip_prefix("file:") == Some(owner.as_str())
                })
            })
        {
            return;
        }
        self.optional_save_requests
            .entry(owner)
            .or_default()
            .push(name);
    }

    pub fn root(&self) -> Option<&Node> {
        self.inventory.get("")
    }
}
pub use reify::{EnginePolicy, ReifyOptions};
