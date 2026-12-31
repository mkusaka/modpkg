//! Workspace selection from npm/cli lib/utils/get-workspaces.js.
mod dispatch;
use modpkg_config::typed_field::js_space;
use modpkg_map_workspaces::{WorkspaceParent, Workspaces, map_workspaces};
use modpkg_package_json::PackageJson;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

pub struct Selection {
    pub workspace_prefix: Option<PathBuf>,
    pub args: Vec<String>,
    pub targets: Vec<(Option<String>, PathBuf)>,
}

/// Pack and URL commands resolve workspace filters only when no package is named.
pub(super) fn package_args(args: &[String]) -> Result<Vec<String>, String> {
    Ok(options(args, false)?.rest)
}

/// Validate explicit workspace switches without looking up any members.
pub(super) fn requested(args: &[String], cfg: &modpkg_config::Config) -> Result<bool, String> {
    let global = cfg.get("global") == Some("true") || cfg.get("location") == Some("global");
    let cli = options(args, global)?;
    let filters = !cli.filters.is_empty() || !cfg.get_all("workspace").is_empty();
    let enabled = configured(args, cfg, filters)?;
    let selected = enabled && (filters || effective_switch(args, cfg) == Some(true));
    if selected && global {
        return Err("Workspaces not supported for global packages".into());
    }
    Ok(selected)
}

pub fn select(args: &[String]) -> Result<Selection, String> {
    select_inner(args, false)
}

pub fn select_implicit(args: &[String]) -> Result<Selection, String> {
    select_inner(args, true)
}

/// Like Config.loadLocalPrefix, global reads stop at the local package
/// without inferring a workspace. Explicit workspace conflicts still go
/// through the normal selector validation.
pub(super) fn select_inspection(args: &[String]) -> Result<Selection, String> {
    inspection_lookup(args, Lookup::Inspection)
}

fn inspection_lookup(args: &[String], lookup: Lookup) -> Result<Selection, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    select_at_inner(
        args,
        !crate::utils::cmd_list::global_requested(args),
        super::prefix::local_prefix()?,
        &cwd,
        lookup,
    )
}

fn select_inner(args: &[String], implicit: bool) -> Result<Selection, String> {
    select_at(
        args,
        implicit,
        super::prefix::local_prefix()?,
        &std::env::current_dir().map_err(|e| e.to_string())?,
    )
}

pub(super) const WORKSPACE_CONFLICT: &str =
    "Cannot use --no-workspaces and --workspace at the same time";

struct Options<'a> {
    all: Option<bool>,
    filters: Vec<&'a str>,
    include_root: Option<bool>,
    rest: Vec<String>,
}

fn options(args: &[String], global: bool) -> Result<Options<'_>, String> {
    parse_options(args, global, false)
}

pub(crate) fn validate_global_scripts(args: &[String]) -> Result<(), String> {
    parse_options(args, true, true).map(|_| ())
}

fn parse_options(args: &[String], global: bool, scripts: bool) -> Result<Options<'_>, String> {
    let mut all = None;
    let mut include_root = None;
    let mut filters = vec![];
    let mut rest = vec![];
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if let Some(value) = switch_value(arg) {
            all = value.parse().ok();
            continue;
        }
        match arg.as_str() {
            "--" => {
                rest.push(arg.clone());
                rest.extend(it.cloned());
                break;
            }
            "--include-workspace-root" | "--include-workspace-root=true" => {
                include_root = Some(true)
            }
            "--no-include-workspace-root" | "--include-workspace-root=false" => {
                include_root = Some(false)
            }
            "-w" | "--workspace" => match it.next().map(String::as_str) {
                // nopt coerces a missing [String, Array] operand to "true".
                // Report the selector without executing a script by accident.
                None | Some("--") if scripts => {
                    filters.push("true");
                    return Err(no_matches(&filters));
                }
                Some(value) => filters.push(value.trim_matches(js_space)),
                None => return Err("EUSAGE: missing workspace".into()),
            },
            s if s.starts_with("--workspace=") || s.starts_with("-w=") => {
                filters.push(s.split_once('=').unwrap().1.trim_matches(js_space))
            }
            _ => rest.push(arg.clone()),
        }
    }
    if all == Some(false) && !filters.is_empty() {
        return Err(WORKSPACE_CONFLICT.into());
    }
    if (all == Some(true) || !filters.is_empty())
        && (global
            || rest
                .iter()
                .take_while(|arg| arg.as_str() != "--")
                .any(|arg| {
                    matches!(
                        arg.as_str(),
                        "-g" | "--global" | "--global=true" | "--location=global"
                    )
                }))
    {
        return Err("Workspaces not supported for global packages".into());
    }
    Ok(Options {
        all,
        filters,
        include_root,
        rest,
    })
}

// Commands without workspace support must reject explicit selection before
// opening a registry connection. Being inside a workspace alone is allowed.
pub(super) fn unscoped_args(args: &[String]) -> Result<Vec<String>, String> {
    let parsed = options(args, false)?;
    if parsed.all == Some(true) || !parsed.filters.is_empty() {
        return Err("ENOWORKSPACES: This command does not support workspaces.".into());
    }
    Ok(parsed.rest)
}

// edit and explore set ignoreImplicitWorkspace = false in npm/cli.
// Reject explicit and inferred selection before touching an installed package.
pub(super) fn local_package_args(args: &[String], prefix: &Path) -> Result<Vec<String>, String> {
    let parsed = options(args, false)?;
    if parsed.all == Some(true)
        || !parsed.filters.is_empty()
        || (parsed.all != Some(false) && super::prefix::workspace_parent(prefix)?.is_some())
    {
        return Err("ENOWORKSPACES: This command does not support workspaces.".into());
    }
    Ok(parsed.rest)
}

// Global installs must reject workspace selectors before interpreting
// positional arguments as packages, without loading any workspace files.
pub(super) fn global_args(args: &[String]) -> Result<Vec<String>, String> {
    Ok(options(args, true)?.rest)
}

// Resolve lexically, without requiring a path or a symlink target to exist.
pub(crate) fn resolved_filter(base: &Path, filter: &str) -> PathBuf {
    let mut target = PathBuf::new();
    for part in base.join(filter).components() {
        if part == std::path::Component::ParentDir {
            target.pop();
        } else {
            target.push(part);
        }
    }
    target
}

fn relative_path<'a>(base: &Path, path: &'a Path) -> std::borrow::Cow<'a, Path> {
    if let Ok(relative) = path.strip_prefix(base) {
        return relative.into();
    }
    let mut prefix = PathBuf::new();
    for parent in base.ancestors().skip(1) {
        prefix.push("..");
        if let Ok(relative) = path.strip_prefix(parent) {
            return prefix.join(relative).into();
        }
    }
    path.into()
}

// get-workspaces.js inserts the root into a Map before the members.
// Replacing the same key keeps its original position and the member path.
fn include_project_root(
    prefix: &Path,
    targets: &mut Vec<(Option<String>, PathBuf)>,
) -> Result<(), String> {
    let pkg = PackageJson::load(prefix)?;
    prepend_root(prefix, pkg.content["name"].as_str(), targets);
    Ok(())
}

// In get-workspaces.js the undefined Map key differs from the string
// "undefined". Only an actual root name can collide with a member.
fn prepend_root(prefix: &Path, name: Option<&str>, targets: &mut Vec<(Option<String>, PathBuf)>) {
    let existing = name.and_then(|name| {
        targets
            .iter()
            .position(|(key, _)| key.as_deref() == Some(name))
    });
    let entry = match existing {
        Some(index) => targets.remove(index),
        None => (Some(name.unwrap_or("undefined").into()), prefix.to_owned()),
    };
    targets.insert(0, entry);
}

pub(super) fn select_at(
    args: &[String],
    implicit: bool,
    prefix: PathBuf,
    cwd: &std::path::Path,
) -> Result<Selection, String> {
    select_at_inner(args, implicit, prefix, cwd, Lookup::Parents)
}

// Script commands load npmrc after locating the root. An empty initial
// selection can still acquire that root via include-workspace-root.
pub(super) fn select_for_scripts(args: &[String]) -> Result<Selection, String> {
    // --prefix changes localPrefix, but BaseCommand.setWorkspaces still
    // resolves sibling filters from the invoking directory inside it.
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    select_at_inner(
        args,
        true,
        super::prefix::local_prefix()?,
        crate::utils::cmd_list::invocation_directory().unwrap_or(&cwd),
        Lookup::Scripts,
    )
}

// Query can include the root through project configuration, even when
// an explicit member filter matches no packages. Resolve it after npmrc.
pub(super) fn select_query(args: &[String]) -> Result<Selection, String> {
    inspection_lookup(args, Lookup::Query)
}

enum Lookup {
    Parents,
    Inspection,
    Query,
    Scripts,
    ConfiguredRoot,
}

/// npm pack and view use the project selected by config, even if it is a member
/// of a larger project. Resolve filters relative to the actual invocation.
pub(super) fn select_for_package(
    args: &[String],
    cfg: &modpkg_config::Config,
) -> Result<Option<Selection>, String> {
    if !requested(args, cfg)? {
        return Ok(None);
    }
    let cli = options(args, false)?;
    let mut effective = vec!["--workspaces".to_owned()];
    let filters = if cli.filters.is_empty() {
        cfg.get_all("workspace")
            .iter()
            .map(String::as_str)
            .collect()
    } else {
        cli.filters
    };
    effective.extend(
        filters
            .into_iter()
            .map(|name| format!("--workspace={name}")),
    );
    if cli
        .include_root
        .unwrap_or_else(|| cfg.get("include-workspace-root") == Some("true"))
    {
        effective.push("--include-workspace-root".into());
    }
    let root = cfg
        .path(modpkg_config::Source::Project)
        .and_then(Path::parent)
        .ok_or("Missing project configuration path")?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    select_at_inner(
        &effective,
        false,
        root.to_owned(),
        &cwd,
        Lookup::ConfiguredRoot,
    )
    .map(Some)
}

fn no_matches(filters: &[&str]) -> String {
    if filters.is_empty() {
        "No workspaces found!".into()
    } else {
        format!(
            "No workspaces found:\n  --workspace={}",
            filters.join(" --workspace=")
        )
    }
}

fn select_at_inner(
    args: &[String],
    implicit: bool,
    prefix: PathBuf,
    cwd: &Path,
    lookup: Lookup,
) -> Result<Selection, String> {
    let scripts = matches!(lookup, Lookup::Scripts);
    let Options {
        all,
        filters,
        include_root,
        rest,
    } = parse_options(args, false, scripts)?;
    let include_root = include_root.unwrap_or(false);
    if implicit
        && all != Some(false)
        && filters.is_empty()
        && let Some((name, root)) = super::prefix::workspace_parent(&prefix)?
    {
        let mut targets = vec![(Some(name), prefix)];
        if include_root {
            include_project_root(&root, &mut targets)?;
        }
        return Ok(Selection {
            workspace_prefix: Some(root),
            args: rest,
            targets,
        });
    }
    if all != Some(true) && filters.is_empty() {
        return Ok(Selection {
            workspace_prefix: None,
            args: rest,
            targets: vec![(None, prefix)],
        });
    }
    let mut root = prefix.clone();
    let inspection = matches!(lookup, Lookup::Inspection | Lookup::Query);
    let explicit = crate::utils::cmd_list::invocation_directory().is_some();
    let mut manifest = if scripts || inspection || explicit {
        super::pkg::load_for_normalize(&root)?
    } else {
        PackageJson::load_for_normalize(&root)?
    };
    // Config.loadLocalPrefix stops at an explicit --prefix. Applying it to a
    // member must not enable selectors for siblings in the parent project.
    let fixed_root = matches!(lookup, Lookup::ConfiguredRoot) || explicit;
    if !fixed_root
        && manifest.content.get("workspaces").is_none()
        && let Some((_, parent)) = super::prefix::workspace_parent(&prefix)?
    {
        manifest = PackageJson::load_for_normalize(&parent)?;
        root = parent;
    }
    // get-workspaces.js normalizes the root even when only children
    // are selected. A failure here must precede any workspace command.
    manifest.normalize()?;
    let pkg = manifest.content;
    let members = map_workspaces(&pkg, &root, &[]).map_err(|e| format!("{}: {}", e.code, e))?;
    if root != prefix && !members.values().any(|path| path == &prefix) {
        return Err("No workspaces found!".into());
    }
    let mut selected = Workspaces::new();
    if filters.is_empty() {
        selected.extend(members);
    } else {
        // get-workspaces.js resolves explicit paths from the invocation
        // directory, or from the prefix for callers outside the project.
        // BaseCommand.setWorkspaces uses process.cwd() before our
        // --prefix chdir. A member can select a sibling relative to itself.
        let cwd = crate::utils::cmd_list::invocation_directory().unwrap_or(cwd);
        let relative_from = if cwd.starts_with(&root) { cwd } else { &root };
        for filter in &filters {
            // Explicit read-only selectors are literal operands, even when
            // empty or dash-prefixed. Keep script/mutation guards separate.
            if !inspection && (filter.is_empty() || filter.starts_with('-')) {
                if scripts
                    && filter
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return Err(no_matches(&filters));
                }
                return Err("EUSAGE: missing workspace".into());
            }
            let target = resolved_filter(relative_from, filter);
            let absolute = (cwd != relative_from).then(|| resolved_filter(cwd, filter));
            let relative_filter = relative_path(&root, absolute.as_deref().unwrap_or(&target));
            let relative_filter = relative_filter.to_string_lossy();
            let raw = WorkspaceParent::new(filter).ok();
            let relative = if relative_filter != *filter {
                WorkspaceParent::new(&relative_filter).ok()
            } else {
                None
            };
            for (name, path) in &members {
                let mut candidate = relative_path(relative_from, path);
                if filter.starts_with("./") {
                    candidate = Path::new(".").join(candidate).into();
                }
                if name == filter
                    || path == &target
                    || raw.as_ref().is_some_and(|glob| glob.is_match(&candidate))
                    || relative
                        .as_ref()
                        .is_some_and(|glob| glob.is_match(&candidate))
                {
                    selected.insert(name.clone(), path.clone());
                }
            }
        }
    }
    let mut targets: Vec<_> = selected
        .into_iter()
        .map(|(name, path)| (Some(name), path))
        .collect();
    if include_root {
        prepend_root(&root, pkg["name"].as_str(), &mut targets);
    }
    if targets.is_empty() && matches!(lookup, Lookup::Parents | Lookup::ConfiguredRoot) {
        return Err(no_matches(&filters));
    }
    Ok(Selection {
        workspace_prefix: Some(root),
        args: rest,
        targets,
    })
}

/// npm/cli ls filters only edges originating at the project root. Explain
/// uses the same selection as seeds for a transitive dependency walk.
pub struct Scope {
    pub(super) requested: Vec<String>,
    names: std::collections::HashSet<String>,
    include_root: bool,
    enabled: bool,
}

// Pack.execWorkspaces and View.execWorkspaces pass a single argument
// to log.warn, so the whole message is the title in npm's log display.
pub(super) fn report_ignored_packages(cfg: &modpkg_config::Config) {
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        let color = cfg.color_for_tty(std::io::stderr().is_terminal());
        let title = "Ignoring workspaces for specified package(s)";
        let prefix = modpkg_cli::display::log_prefix("mod", "warn", title, color);
        eprintln!("{prefix}");
    }
}

pub(super) fn report_ignored_config(cfg: &modpkg_config::Config, message: Option<String>) {
    if !matches!(cfg.get("loglevel"), Some("silent" | "error"))
        && let Some(message) = message
    {
        let safe = crate::utils::error_message::terminal(&message);
        let color = cfg.color_for_tty(std::io::stderr().is_terminal());
        let prefix = modpkg_cli::display::log_prefix("mod", "warn", "config", color);
        eprintln!("{prefix} {safe}");
    }
}

impl Selection {
    /// install.js and ci.js use npm.prefix for the tree, including when
    /// invoked below a package with no workspaces. Preserve the caller for
    /// relative package requests and INIT_CWD just as with explicit --prefix.
    pub(super) fn enter_install_root(&self) -> Result<(), String> {
        let root = if let Some(root) = &self.workspace_prefix {
            root
        } else {
            let [(None, root)] = self.targets.as_slice() else {
                return Err("No workspaces found!".into());
            };
            if root == &std::env::current_dir().map_err(|e| e.to_string())? {
                return Ok(());
            }
            root
        };
        crate::utils::cmd_list::change_directory(root).map_err(|e| e.to_string())
    }

    /// Config.loadLocalPrefix ignores the invoking member's npmrc even
    /// when the filter targets a sibling. Capture it before install and ci
    /// change into the project root. An explicit prefix skips discovery.
    pub(super) fn ignored_config(&self) -> Option<String> {
        let root = self.workspace_prefix.as_ref()?;
        if crate::utils::cmd_list::invocation_directory().is_some() {
            return None;
        }
        let member = super::prefix::local_prefix().ok()?;
        if &member == root || !member.starts_with(root) {
            return None;
        }
        let message = modpkg_config::Config::ignored_workspace_config(&member)?;
        if self.targets.iter().any(|(_, path)| path == &member)
            || matches!(super::prefix::workspace_parent(&member), Ok(Some((_, owner))) if owner == *root)
        {
            Some(message)
        } else {
            None
        }
    }

    pub(super) fn warn_ignored_config(&self, cfg: &modpkg_config::Config) {
        report_ignored_config(cfg, self.ignored_config());
    }

    pub(super) fn require_targets(&self, args: &[String]) -> Result<(), String> {
        if self.targets.is_empty() {
            return Err(no_matches(&options(args, false)?.filters));
        }
        Ok(())
    }

    pub(super) fn script_targets(
        self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<Self, String> {
        let selected = self.configured_targets(args, cfg)?.unwrap_or(self);
        selected.require_targets(args)?;
        Ok(selected)
    }

    pub fn scope(&self, args: &[String]) -> Scope {
        self.scope_with(args, enabled(args))
    }

    pub(super) fn configured_scope(
        &self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<Scope, String> {
        let enabled = configured(args, cfg, self.workspace_prefix.is_some())?;
        Ok(self.scope_with(args, enabled))
    }

    /// Resolve configured selectors with the same declared paths as -w.
    /// A CLI -w overrides the configured filter. --workspaces and an
    /// implicit member cwd only select workspace mode or its defaults.
    pub(super) fn configured_targets(
        &self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<Option<Self>, String> {
        let enabled = configured(args, cfg, self.workspace_prefix.is_some())?;
        let filters = cfg.get_all("workspace");
        if !enabled && !filters.is_empty() {
            return Err(WORKSPACE_CONFLICT.into());
        }
        if !enabled
            || self.workspace_prefix.is_none()
                && filters.is_empty()
                && effective_switch(args, cfg) != Some(true)
        {
            return Ok(None);
        }
        if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
            return Err("Workspaces not supported for global packages".into());
        }
        let cli = options(args, false)?;
        let include_root = cli
            .include_root
            .unwrap_or_else(|| cfg.get("include-workspace-root") == Some("true"));
        if let Some(prefix) = &self.workspace_prefix
            && (filters.is_empty() || !cli.filters.is_empty())
        {
            if !include_root || self.targets.iter().any(|(_, path)| path == prefix) {
                return Ok(None);
            }
            let mut targets = self.targets.clone();
            include_project_root(prefix, &mut targets)?;
            return Ok(Some(Self {
                workspace_prefix: Some(prefix.clone()),
                args: self.args.clone(),
                targets,
            }));
        }

        let prefix = self
            .workspace_prefix
            .as_ref()
            .or_else(|| self.targets.first().map(|(_, path)| path))
            .ok_or("No workspaces found!")?;
        let mut effective = vec!["--workspaces".to_owned()];
        effective.extend(filters.iter().map(|name| format!("--workspace={name}")));
        if include_root {
            effective.push("--include-workspace-root".into());
        }
        let current = std::env::current_dir().map_err(|e| e.to_string())?;
        let cwd = crate::utils::cmd_list::invocation_directory().unwrap_or(&current);
        let mut selected = select_at(&effective, false, prefix.clone(), cwd)?;
        selected.args.clone_from(&self.args);
        Ok(Some(selected))
    }

    pub(super) fn inspection_targets(
        &self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<Option<Self>, String> {
        // Configured selectors must use the same fixed project and original
        // working directory as explicit selectors.
        if crate::utils::cmd_list::invocation_directory().is_some()
            && self.workspace_prefix.is_none()
        {
            return select_for_package(args, cfg);
        }
        self.configured_targets(args, cfg)
    }

    // BaseCommand.setWorkspaces never counts the project root as an
    // Arborist command's workspace match. Root dependencies are included
    // only after a member has matched. Otherwise an empty name set would
    // accidentally remove all filtering from ls, explain and outdated.
    pub(super) fn inspection_scope(
        &self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<Scope, String> {
        super::run_script::engines::check_project_developer(cfg)?;
        let configured = self.inspection_targets(args, cfg)?;
        let selected = configured.as_ref().unwrap_or(self);
        selected.require_workspace_member(args, cfg)?;
        selected.configured_scope(args, cfg)
    }

    pub(super) fn require_workspace_member(
        &self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<(), String> {
        if let Some(root) = &self.workspace_prefix
            && self.targets.iter().all(|(_, path)| path == root)
        {
            let mut filters = options(args, false)?.filters;
            if filters.is_empty() {
                filters.extend(cfg.get_all("workspace").iter().map(String::as_str));
            }
            return Err(no_matches(&filters));
        }
        Ok(())
    }

    pub(super) fn effective_scope(
        &self,
        args: &[String],
        cfg: &modpkg_config::Config,
    ) -> Result<Scope, String> {
        let configured = self.configured_targets(args, cfg)?;
        let selected = configured.as_ref().unwrap_or(self);
        selected.require_workspace_member(args, cfg)?;
        selected.configured_scope(args, cfg)
    }

    fn scope_with(&self, args: &[String], enabled: bool) -> Scope {
        let names = self
            .targets
            .iter()
            .filter(|(_, path)| Some(path) != self.workspace_prefix.as_ref())
            .filter_map(|(name, _)| name.clone())
            .collect();
        let include_root = self
            .workspace_prefix
            .as_ref()
            .is_none_or(|root| self.targets.iter().any(|(_, path)| path == root));
        Scope {
            // A removed member is no longer in the selected workspace map.
            // Retain literal selectors for comparison with the old lock.
            requested: options(args, false)
                .map(|opts| opts.filters.into_iter().map(str::to_owned).collect())
                .unwrap_or_default(),
            names,
            include_root,
            enabled,
        }
    }
}

impl Scope {
    pub(super) fn includes_root(&self) -> bool {
        self.include_root
    }

    pub(super) fn selects_members(&self) -> bool {
        !self.names.is_empty()
    }

    pub fn filtered(&self) -> bool {
        !self.enabled || self.selects_members()
    }

    pub fn accepts(&self, edge: &modpkg_arborist::Edge) -> bool {
        if !edge.from.is_empty() {
            return true;
        }
        if edge.kind == modpkg_arborist::EdgeType::Workspace {
            self.enabled && (self.names.is_empty() || self.names.contains(&edge.name))
        } else {
            self.include_root
        }
    }

    // libnpmfund and explain.js both treat an empty filter as unrestricted.
    // They select named workspace members without adding root dependencies.
    pub(super) fn member_dependencies<'a>(
        &self,
        tree: &'a modpkg_arborist::Tree,
    ) -> Option<std::collections::HashSet<&'a str>> {
        self.selected_members(tree, false)
    }

    fn selected_members<'a>(
        &self,
        tree: &'a modpkg_arborist::Tree,
        include_root: bool,
    ) -> Option<std::collections::HashSet<&'a str>> {
        if self.names.is_empty() {
            return None;
        }
        let names: Vec<_> = self.names.iter().map(String::as_str).collect();
        let members = tree.workspace_dependency_set(&names, include_root, |_, _| {});
        (!members.is_empty()).then(|| members.into_iter().collect())
    }

    pub(super) fn explain_dependencies<'a>(
        &self,
        tree: &'a modpkg_arborist::Tree,
    ) -> Option<std::collections::HashSet<&'a str>> {
        if self.enabled {
            return self.member_dependencies(tree);
        }
        let root = tree.exclude_workspaces_dependency_set();
        (!root.is_empty()).then(|| root.into_iter().collect())
    }

    pub(super) fn outdated_dependencies<'a>(
        &self,
        tree: &'a modpkg_arborist::Tree,
    ) -> Option<std::collections::HashSet<&'a str>> {
        if self.enabled {
            return self.selected_members(tree, self.include_root);
        }
        self.explain_dependencies(tree)
    }

    pub fn dependencies<'a>(
        &self,
        tree: &'a modpkg_arborist::Tree,
    ) -> Option<std::collections::HashSet<&'a str>> {
        self.install_dependencies(tree, modpkg_arborist::Flags::default(), false)
    }

    // An isolated diff is filtered after npm removes omitted edges from
    // workspace and project owners. Registry packages keep their own edges.
    pub(super) fn install_dependencies<'a>(
        &self,
        tree: &'a modpkg_arborist::Tree,
        omit: modpkg_arborist::Flags,
        linked: bool,
    ) -> Option<std::collections::HashSet<&'a str>> {
        use modpkg_arborist::EdgeType;
        if self.enabled && self.names.is_empty() {
            return None;
        }
        let root = tree.root()?;
        let workspaces: std::collections::HashSet<_> = root
            .edges_out
            .values()
            .filter(|edge| edge.kind == EdgeType::Workspace)
            .filter_map(|edge| edge.spec.strip_prefix("file:"))
            .collect();
        let mut selected = std::collections::HashSet::new();
        let mut pending = vec![root];
        let omit_edges = omit.dev || omit.peer || omit.optional;
        while let Some(node) = pending.pop() {
            let owner = omit_edges
                && (node.location.is_empty() || workspaces.contains(node.location.as_str()));
            for edge in node.edges_out.values() {
                // The isolated root's dependency proxies include declared
                // member links even if member selection itself is disabled.
                let declared = linked
                    && self.include_root
                    && node.location.is_empty()
                    && edge.kind == EdgeType::Workspace
                    && root.declares_isolated_dependency(&edge.name, omit);
                if !declared && !self.accepts(edge) {
                    continue;
                }
                if owner
                    && (omit.dev && edge.kind == EdgeType::Dev
                        || omit.peer && edge.peer()
                        || omit.optional && edge.optional())
                {
                    continue;
                }
                let loc = if edge.kind == EdgeType::Workspace {
                    edge.spec.strip_prefix("file:")
                } else {
                    edge.to.as_deref()
                };
                let Some(dep) = loc.and_then(|loc| tree.inventory.get(loc)) else {
                    continue;
                };
                if !self.enabled
                    && !linked
                    && workspaces.contains(dep.target.as_deref().unwrap_or(&dep.location))
                {
                    continue;
                }
                if selected.insert(dep.location.as_str()) {
                    pending.push(dep)
                }
                if let Some(target) = dep
                    .target
                    .as_deref()
                    .and_then(|loc| tree.inventory.get(loc))
                    && selected.insert(target.location.as_str())
                {
                    pending.push(target)
                }
            }
        }
        Some(selected)
    }
}

// npm/cli test/lib/arborist-cmd.js, workspace selection before exec.
#[cfg(test)]
mod arborist_cmd {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn nullable_workspace_switches_reset_prior_selection() {
        for flag in ["--workspaces=null", "--no-workspaces=null"] {
            let args =
                ["--no-workspaces", flag, "-w", "app", "--", "--workspaces"].map(String::from);
            let parsed = options(&args, false).unwrap();
            assert_eq!(parsed.all, None);
            assert_eq!(parsed.filters, ["app"]);
            assert_eq!(parsed.rest, ["--", "--workspaces"]);
            assert_eq!(explicit_switch(&args), None);
            assert!(enabled(&args));
        }
    }

    #[test]
    fn literal_workspace_switches_never_change_tree_selection() {
        for (before, after, expected) in [
            ("--workspaces", "--no-workspaces", true),
            ("--workspaces=false", "--workspaces=true", false),
        ] {
            let args = [before, "--", after].map(String::from);
            let parsed = options(&args, false).unwrap();
            assert_eq!(parsed.rest, ["--", after]);
            assert_eq!(parsed.all, Some(expected));
            assert_eq!(enabled(&args), expected);
        }
    }

    // npm/cli test/lib/arborist-cmd.js:128. Exercise an actual discovery
    // failure and require the complete diagnostic to reach the caller.
    #[test]
    fn propagate_workspace_error() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let pkg = json!({"name":"root","workspaces":["a","b"]});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        for child in ["a", "b"] {
            let path = root.join(child);
            fs::create_dir(&path).unwrap();
            fs::write(path.join("package.json"), r#"{"name":"duplicate"}"#).unwrap();
        }
        let error = map_workspaces(&pkg, root, &[]).unwrap_err();
        assert_eq!(error.code, "EDUPLICATEWORKSPACE");
        let args = ["--workspace=a".to_owned(), "foo".to_owned()];
        let Err(message) = select_at(&args, false, root.to_owned(), root) else {
            panic!("workspace discovery unexpectedly succeeded");
        };
        assert_eq!(message, format!("{}: {}", error.code, error));
    }

    #[test]
    fn workspaces_by_name_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("prefix");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("package.json"),json!({"name":"simple-workspaces-list","version":"1.1.1","workspaces":["a","b","group/*"]}).to_string()).unwrap();
        for (name, location) in [
            ("a", "a"),
            ("b", "b"),
            ("c", "group/c"),
            ("d", "group/d"),
            ("abbrev", "node_modules/abbrev"),
        ] {
            fs::create_dir_all(root.join(location)).unwrap();
            let mut pkg = json!({"name":name,"version":"1.0.0"});
            if name == "abbrev" {
                pkg["version"] = json!("1.1.1");
            }
            if name == "c" {
                pkg["dependencies"] = json!({"abbrev":"^1.1.1"});
            }
            fs::write(root.join(location).join("package.json"), pkg.to_string()).unwrap();
        }
        #[cfg(unix)]
        for name in ["a", "b"] {
            std::os::unix::fs::symlink(format!("../{name}"), root.join("node_modules").join(name))
                .unwrap();
        }
        let full = root.join("a");
        for (filters, expected, inside) in [
            (vec!["a"], vec!["a"], true),
            (vec!["./a"], vec!["a"], true),
            (vec![full.to_str().unwrap()], vec!["a"], true),
            (vec!["a", "c"], vec!["a", "c"], true),
            (vec!["./a", "group/c"], vec!["a", "c"], true),
            (vec!["./group"], vec!["c", "d"], true),
            (vec!["a", "c"], vec!["a", "c"], false),
        ] {
            let mut args: Vec<_> = filters.iter().map(|f| format!("--workspace={f}")).collect();
            if filters == ["a"] {
                args.push("foo".into());
            }
            let result = select_at(
                &args,
                true,
                root.clone(),
                if inside { &root } else { dir.path() },
            )
            .unwrap();
            assert_eq!(
                result
                    .targets
                    .into_iter()
                    .map(|(name, _)| name.unwrap())
                    .collect::<Vec<_>>(),
                expected
            );
            if filters == ["a"] {
                assert_eq!(result.args, ["foo"]);
            } else {
                assert!(result.args.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod upstream;

fn enabled(args: &[String]) -> bool {
    explicit_switch(args).unwrap_or(true)
}

// Selection consumes CLI workspace switches before loading project config.
// An explicit invocation still takes precedence over npmrc and environment.
pub(super) fn configured(
    args: &[String],
    cfg: &modpkg_config::Config,
    selected: bool,
) -> Result<bool, String> {
    let enabled = effective_switch(args, cfg) != Some(false);
    if selected && !enabled {
        return Err(WORKSPACE_CONFLICT.into());
    }
    Ok(enabled)
}

// An explicit null restores implicit workspace selection even when an
// npmrc or environment layer explicitly enables or disables workspaces.
fn effective_switch(args: &[String], cfg: &modpkg_config::Config) -> Option<bool> {
    match explicit_value(args) {
        Some(value) => value.parse().ok(),
        None => cfg.get("workspaces").and_then(|v| v.parse().ok()),
    }
}

pub(super) fn explicit_switch(args: &[String]) -> Option<bool> {
    explicit_value(args).and_then(|v| v.parse().ok())
}

fn switch_value(flag: &str) -> Option<&'static str> {
    match flag {
        "--no-workspaces" | "--workspaces=false" => Some("false"),
        "--workspaces" | "--workspaces=true" | "-ws" => Some("true"),
        "--workspaces=null" | "--no-workspaces=null" => Some("null"),
        _ => None,
    }
}

fn explicit_value(args: &[String]) -> Option<&'static str> {
    let end = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    args[..end].iter().rev().find_map(|arg| switch_value(arg))
}
