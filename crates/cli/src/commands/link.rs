//! Local directory, global registration and registry sources for npm link.
mod batch;
mod review;
use crate::utils::exit_handler::ExitHandler;
use modpkg_config::{Config, Source};
use modpkg_npm_package_arg::{Kind, PackageSpec, npa};
use modpkg_package_json::PackageJson;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::IsTerminal,
    path::{Path, PathBuf},
};

pub(super) fn check(name: &str) -> Result<(), String> {
    if !modpkg_validate_npm_package_name::validate(name).valid_for_old_packages
        || name.split('/').any(|part| {
            part.starts_with('.')
                || part.ends_with('.')
                || part.eq_ignore_ascii_case("node_modules")
                || part.contains(['\\', ':'])
        })
    {
        return Err("EINVALIDPACKAGENAME".into());
    }
    Ok(())
}

// Only named registry requests may reach the implicit global install.
// The selector belongs to resolution, never to a filesystem component.
pub(super) fn registry_name(spec: &PackageSpec) -> Result<&str, String> {
    if !matches!(spec.kind, Kind::Version | Kind::Range | Kind::Tag) {
        return Err("EINVALIDPACKAGENAME".into());
    }
    let name = spec.name.as_deref().ok_or("EINVALIDPACKAGENAME")?;
    check(name)?;
    Ok(name)
}

pub(super) fn directory(path: &Path) -> Result<(), String> {
    if path.is_symlink() {
        return Err(format!("Refusing symlink directory {}", path.display()));
    }
    fs::create_dir_all(path).map_err(|e| e.to_string())
}

fn place(
    source: &Path,
    modules: &Path,
    global: bool,
    bins: bool,
    dry: bool,
) -> Result<String, String> {
    place_with_status(source, modules, global, bins, dry).map(|(name, _)| name)
}

/// Return whether the plan adds a link, including in dry-run mode.
pub(super) fn place_with_status(
    source: &Path,
    modules: &Path,
    global: bool,
    bins: bool,
    dry: bool,
) -> Result<(String, bool), String> {
    // Global install checks and reports repairs itself after placement.
    let mode = if bins { Bins::New } else { Bins::Disabled };
    batch::transaction(|changes| place_tracked(source, modules, global, mode, dry, changes))
        .map(|(name, status)| (name, status == Placement::Added))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bins {
    Disabled,
    New,
    Repair,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    Added,
    Changed,
    Kept,
}

// Arborist diff.js reports CHANGE for missing commands. Rebuild only
// wholly absent launcher sets, so a partial Windows set or another
// package's executable cannot be replaced or removed by rollback.
fn missing_bins(
    dest: &Path,
    manifest: &serde_json::Value,
    global: bool,
) -> Result<Option<serde_json::Value>, String> {
    use modpkg_bin_links::{LinkRequest, Platform};

    let Some(request) = LinkRequest::new(dest, manifest, global, global, false) else {
        return Ok(None);
    };
    let plans = request
        .link_bins(Platform::native())
        .map_err(|e| e.to_string())?;
    let mut missing = serde_json::Map::new();
    'command: for plan in plans {
        for file in plan.files {
            match file.symlink_metadata() {
                Ok(_) => continue 'command,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let name = plan
            .to
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid bin")?;
        let executable = plan.source.strip_prefix(dest).map_err(|e| e.to_string())?;
        let file = executable.to_string_lossy();
        missing.insert(name.into(), file.as_ref().into());
    }
    if missing.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::json!({"bin":missing})))
}

// Link.linkInstall reads directory sources through PackageJson.normalize.
// Expand implicit commands for both placement and lock serialization without
// rewriting the source or changing the treatment of explicit bin entries.
fn source_package(source: &Path) -> Result<PackageJson, String> {
    let mut pkg = super::pkg::load_for_normalize(source)?;
    modpkg_package_json::check_id_fields(&pkg.content)?;
    PackageJson::validate_bin_declarations(&pkg.content)?;
    expand_directory_bins(&mut pkg)?;
    Ok(pkg)
}

pub(super) fn expand_directory_bins(pkg: &mut PackageJson) -> Result<(), String> {
    use modpkg_package_json::has_content;
    if !has_content(&pkg.content["bin"]) && has_content(&pkg.content["directories"]["bin"]) {
        pkg.normalize_steps(&["binDir"], None)?;
    }
    Ok(())
}

fn place_tracked(
    source: &Path,
    modules: &Path,
    global: bool,
    mode: Bins,
    dry: bool,
    changes: &mut batch::Changes,
) -> Result<(String, Placement), String> {
    let source = source.canonicalize().map_err(|e| e.to_string())?;
    let mut manifest = source_package(&source)?.content;
    let name = manifest["name"]
        .as_str()
        .ok_or("Missing name in local package")?
        .to_owned();
    check(&name)?;
    let dest = modules.join(&name);
    if source == dest || modules.is_symlink() || dest.parent().is_some_and(Path::is_symlink) {
        return Err("EINVALIDLOCATION".into());
    }
    let reuse = dest.is_symlink() && dest.canonicalize().ok().as_ref() == Some(&source);
    let bins = mode != Bins::Disabled;
    if reuse && mode != Bins::Repair {
        return Ok((name, Placement::Kept));
    }
    if !reuse && dest.symlink_metadata().is_ok() {
        return Err(format!("EEXIST: {}", dest.display()));
    }
    if bins {
        let target = modpkg_bin_links::bin_target(&dest, global).map_err(|e| e.to_string())?;
        if target.is_symlink() {
            return Err("EINVALIDLOCATION: unexpected bin symlink".into());
        }
        if reuse {
            let Some(repairs) = missing_bins(&dest, &manifest, global)? else {
                return Ok((name, Placement::Kept));
            };
            manifest = repairs;
        } else {
            for bin in modpkg_bin_links::get_paths(&dest, &manifest, global, global)
                .map_err(|e| e.to_string())?
            {
                if bin.symlink_metadata().is_ok() {
                    return Err(format!("EEXIST: {}", bin.display()));
                }
            }
        }
    }
    let status = if reuse {
        Placement::Changed
    } else {
        Placement::Added
    };
    if dry {
        return Ok((name, status));
    }
    directory(modules)?;
    let parent = dest.parent().ok_or("Invalid link target")?;
    directory(parent)?;
    let dir = parent.canonicalize().map_err(|e| e.to_string())?;
    if !reuse {
        #[cfg(unix)]
        {
            let target = modpkg_npm_package_arg::relative(&dir, &source);
            std::os::unix::fs::symlink(target, &dest).map_err(|e| e.to_string())?;
        }
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&source, &dest).map_err(|e| e.to_string())?;
    }
    let result = if bins {
        modpkg_bin_links::BinLinks::default()
            .link(&dest, &manifest, global, global, false)
            .map(|_| ())
    } else {
        Ok(())
    };
    let commands = bins.then_some((manifest, global));
    changes.register(dest, source, dir, commands, !reuse);
    result.map_err(|e| e.to_string())?;
    Ok((name, status))
}

fn global_base(prefix: &Path) -> PathBuf {
    if cfg!(windows) {
        prefix.to_path_buf()
    } else {
        prefix.join("lib")
    }
}

pub(super) fn completion() -> Result<Vec<String>, String> {
    let cfg = Config::load(Path::new(".")).map_err(|e| e.to_string())?;
    let Some(prefix) = cfg
        .get("prefix")
        .filter(|s| cfg.source("prefix") != Some(Source::Project) && Path::new(s).is_absolute())
    else {
        return Ok(vec![]);
    };
    super::global::installed_names(&global_base(Path::new(prefix)).join("node_modules"), false)
}

fn file_spec(root: &Path, source: &Path) -> Result<String, String> {
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let target = source.canonicalize().map_err(|e| e.to_string())?;
    let common = base
        .components()
        .zip(target.components())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 || target == base {
        return Err("EINVALIDLOCATION: expected another package on the same volume".into());
    }
    let mut relative = PathBuf::new();
    for _ in base.components().skip(common) {
        relative.push("..")
    }
    relative.extend(target.components().skip(common));
    let spec = relative
        .to_str()
        .ok_or("Invalid dependency path")?
        .replace('\\', "/");
    Ok(format!("file:{spec}"))
}

// reify-output.js counts the full reachable tree, including pre-existing
// dependencies. Inspect only sibling paths supplied by the reviewed plan,
// never external paths inferred from a lock or an installed symlink.
fn saved_funding(project: &Path, sources: &[LinkInput], cfg: &Config) -> Option<u64> {
    let root = project.canonicalize().ok()?;
    let boundary = root.parent()?;
    let mut approved = vec![];
    for input in sources {
        if input.omitted || !input.register || input.source.is_symlink() {
            continue;
        }
        let dir = input.source.canonicalize().ok()?;
        if dir.parent() == Some(boundary) && dir != root {
            approved.push(format!("../{}", dir.file_name()?.to_str()?));
        }
    }
    let locations = approved.iter().map(String::as_str).collect::<Vec<_>>();
    let arb = modpkg_arborist::Arborist::new(project);
    let tree = if locations.is_empty() {
        arb.load_actual()
    } else {
        arb.load_actual_with_external_packages(boundary, &locations)
    };
    super::ci::funding_count(cfg, &tree.ok()?).ok()
}

// npm/cli 7acc3775 Arborist #checkEngineAndPlatform visits both the
// Link and its target in each ideal tree. A strict error stops at the
// first entry, while a warning is reported for each inventory node.
fn check_link_requirements(dir: &Path, cfg: &Config) -> Result<(), String> {
    check_directory(&super::pkg::load_for_normalize(dir)?.content, cfg)
}

pub(super) fn check_directory(pkg: &serde_json::Value, cfg: &Config) -> Result<(), String> {
    check_link_target(pkg, cfg)?;
    super::run_script::engines::check(pkg, cfg, false, false)
}

// Node.shouldOmit excludes a project's link but not its external target.
// Even an omitted dev or peer link has one required engine check.
pub(super) fn check_link_target(pkg: &serde_json::Value, cfg: &Config) -> Result<(), String> {
    super::run_script::engines::check(pkg, cfg, false, false)?;
    check_host_platform(pkg, cfg)
}

pub(super) fn check_host_platform(pkg: &serde_json::Value, cfg: &Config) -> Result<(), String> {
    use modpkg_npm_install_checks::{Environment, check_platform};

    // Arborist uses the host for required packages. Explicit platform
    // overrides only enter the optional branch of #checkEngineAndPlatform.
    let host = Environment::current();
    let force = cfg.get("force") == Some("true");
    check_platform(pkg, force, host).map_err(|error| {
        let id = match (pkg["name"].as_str(), pkg["version"].as_str()) {
            (Some(name), Some(version)) => format!("{name}@{version}"),
            _ => "undefined".to_owned(),
        };
        format!("EBADPLATFORM: {}", error.platform_message(&id, host))
    })
}

// The optional branch ignores --force and --engine-strict. Incompatible
// targets stay in the public lock without creating a local link.
pub(super) fn optional_compatible(pkg: &serde_json::Value, cfg: &Config) -> bool {
    use modpkg_npm_install_checks::{check_engine, check_platform};

    let node = if pkg["engines"]["node"].is_string() {
        super::run_script::engines::node_runtime()
    } else {
        None
    };
    let npm = Some(super::script_env::NPM_VERSION);
    let platform = super::ci::options(cfg, false).platform.unwrap();
    check_engine(pkg, npm, node, false).is_ok() && check_platform(pkg, false, platform).is_ok()
}

fn global_error() -> String {
    "ELINKGLOBAL: link should never be --global.\nPlease re-run this command with --local".into()
}

struct LinkInput {
    source: PathBuf,
    register: bool,
    omitted: bool,
}

pub fn link(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    use crate::utils::reify_output::{self, diff};
    let started = std::time::Instant::now();
    let mut flags = Vec::new();
    let mut selected = super::workspaces::select_implicit(args)?;
    let mut allow_all = false;
    let mut prefix = None;
    let mut specs = vec![];
    let operands = std::mem::take(&mut selected.args);
    let mut it = operands.iter().peekable();
    while let Some(arg) = it.next() {
        let key = arg.split_once('=').map_or(arg.as_str(), |(key, _)| key);
        if arg == "--" {
            specs.extend(it.map(String::as_str));
            break;
        }
        let key = match key {
            "-f" => "--force",
            "-l" => "--long",
            "-p" => "--parseable",
            "-E" => "--save-exact",
            "-B" => "--save-bundle",
            "-S" => "--save",
            _ => key,
        };
        if matches!(key, "--color" | "--no-color") {
            let value = arg.split_once('=').map(|(_, raw)| raw).or_else(|| {
                it.next_if(|s| matches!(s.as_str(), "always" | "true" | "false"))
                    .map(String::as_str)
            });
            flags.push(format!("{key}={}", value.unwrap_or("true")));
            continue;
        }
        let flag = key.strip_prefix("--no-").or_else(|| key.strip_prefix("--"));
        let boolean = matches!(
            flag,
            Some(
                "bin-links"
                    | "dry-run"
                    | "long"
                    | "parseable"
                    | "progress"
                    | "unicode"
                    | "update-notifier"
                    | "dev"
                    | "production"
                    | "optional"
                    | "fund"
                    | "json"
                    | "offline"
                    | "prefer-offline"
                    | "prefer-online"
                    | "audit"
                    | "ignore-scripts"
                    | "foreground-scripts"
                    | "strict-allow-scripts"
                    | "strict-npmrc"
                    | "engine-strict"
                    | "strict-peer-deps"
                    | "prefer-dedupe"
                    | "legacy-peer-deps"
                    | "install-links"
                    | "legacy-bundling"
                    | "global-style"
                    | "format-package-lock"
                    | "package-lock"
                    | "package-lock-only"
                    | "force"
                    | "save"
                    | "save-exact"
                    | "save-bundle"
            )
        );
        let save_type = super::install::save_type(key).is_some();
        if boolean || save_type {
            let save = save_type || matches!(flag, Some("save" | "save-exact" | "save-bundle"));
            let nullable = matches!(flag, Some("production" | "optional"));
            let value = arg.split_once('=').map(|(_, v)| v).or_else(|| {
                it.next_if(|v| match v.as_str() {
                    "true" | "false" => true,
                    "null" => nullable,
                    _ => false,
                })
                .map(String::as_str)
            });
            let enabled = match value {
                Some("null") if nullable => {
                    flags.push(format!("{key}=null"));
                    continue;
                }
                None | Some("true" | "") => true,
                Some("false") => false,
                Some(raw) if save && !raw.starts_with('-') => {
                    specs.push(raw);
                    true
                }
                _ => return Err(format!("EUSAGE: expected a boolean for {key}")),
            };
            // nopt consumes separated booleans. Keep explicit audit
            // requests unsupported until link can report the audit result.
            if flag == Some("audit") {
                if !matches!(
                    (key, value),
                    ("--audit", Some("false")) | ("--no-audit", None | Some("true"))
                ) {
                    return Err(format!("EUSAGE: unsupported link option {arg}"));
                }
                flags.push("--no-audit".into());
                continue;
            }
            flags.push(format!("{key}={enabled}"));
            continue;
        }
        let takes_value = matches!(
            key,
            "--registry"
                | "--cache"
                | "--fetch-retries"
                | "--fetch-timeout"
                | "--os"
                | "--cpu"
                | "--libc"
                | "--allow-directory"
                | "--allow-file"
                | "--allow-remote"
                | "--allow-git"
                | "--userconfig"
                | "--globalconfig"
                | "--user-agent"
                | "--script-shell"
                | "--lockfile-version"
                | "--install-strategy"
                | "--loglevel"
                | "--omit"
                | "--include"
                | "--only"
                | "--also"
        );
        match arg.as_str() {
            "--prefix" => prefix = Some(it.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => prefix = Some(&s[9..]),
            _ if takes_value && key == arg.as_str() => {
                flags.push(arg.clone());
                flags.push(it.next().ok_or("EUSAGE: missing value")?.clone());
            }
            "--dangerously-allow-all-scripts" | "--no-dangerously-allow-all-scripts" => {
                allow_all = arg == "--dangerously-allow-all-scripts";
                flags.push(arg.clone());
            }
            _ if takes_value => flags.push(arg.clone()),
            "-s" | "--silent" | "--no-script-shell" | "--no-only" | "--no-also" => {
                flags.push(arg.clone());
            }
            "-q" | "--quiet" => flags.push("--loglevel=warn".into()),
            "--global" | "-g" | "--global=true" => return Err(global_error()),
            "--global=false" | "--location=user" | "--location=project" => flags.push(arg.clone()),
            s if s.starts_with('-') => return Err(format!("EUSAGE: unsupported link option {s}")),
            s => specs.push(s),
        }
    }
    // Link.exec overrides install-links, including an explicit true.
    flags.push("--install-links=false".into());
    let owner = selected
        .workspace_prefix
        .as_ref()
        .or_else(|| selected.targets.first().map(|(_, path)| path))
        .ok_or("No workspaces found!")?
        .clone();
    let project = owner.as_path();
    let cfg = super::ci::config_at(&flags, project)?;
    exit.configure_output(&cfg);
    let json = exit.json;
    super::script_env::report_legacy(&cfg, &flags);
    super::ci::lockfile_version(&cfg)?;
    // Link.linkInstall only saves on explicit opt-in. A selected save
    // type also enables saving independently of the generic save flag.
    let types = super::install::SAVE_TYPES;
    let section = types
        .into_iter()
        .find(|(key, _)| cfg.source(key) == Some(Source::Cli))
        .or_else(|| {
            types
                .into_iter()
                .find(|(key, _)| cfg.get(key) == Some("true"))
        })
        .and_then(|(key, name)| (cfg.get(key) == Some("true")).then_some(name));
    let save = section.is_some()
        || (cfg.source("save") != Some(Source::Default) && cfg.get("save") == Some("true"));
    let bins = cfg.get("bin-links") != Some("false");
    let mode = if bins { Bins::Repair } else { Bins::Disabled };
    let lock_only = cfg.get("package-lock-only") == Some("true");
    let dry = cfg.get("dry-run") == Some("true") || lock_only;
    let strict = cfg.get("strict-allow-scripts") == Some("true");
    let ignore = cfg.get("ignore-scripts") == Some("true");
    if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
        return Err(global_error());
    }
    if prefix.is_none() && cfg.source("prefix") == Some(Source::Project) {
        return Err("Project-defined global prefix is not supported".into());
    }
    crate::base_cmd::warn_force(&cfg);
    // npm uses the local prefix for checkDevEngines. Only an explicit
    // --prefix changes that owner; npm_config_prefix selects the store.
    if let Some(path) = prefix {
        let owner = Path::new(path);
        if owner.is_absolute() && !owner.is_symlink() && !owner.join("package.json").is_symlink() {
            super::run_script::engines::check_developer(owner, &cfg)?;
        }
    } else {
        super::run_script::engines::check_project_developer(&cfg)?;
    }
    let prefix = PathBuf::from(
        prefix
            .or_else(|| cfg.get("prefix"))
            .ok_or("Missing prefix")?,
    );
    if !prefix.is_absolute() {
        return Err("Expected absolute prefix".into());
    }
    let base = global_base(&prefix);
    let global = base.join("node_modules");
    let mut selected = selected.script_targets(args, &cfg)?;
    let local = project.join("node_modules");
    let path_arg =
        |s: &str| Path::new(s).is_absolute() || s.starts_with('.') || s.starts_with("file:");
    // Link.exec filters path.resolve(arg) before choosing linkPkg or
    // linkInstall, even for empty strings or a missing intermediate path.
    // Keep the existing alias guard for links back into the owner.
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let caller = crate::utils::cmd_list::invocation_directory().unwrap_or(&cwd);
    specs.retain(|s| {
        let path = super::workspaces::resolved_filter(caller, s);
        if path == project {
            return false;
        }
        !path_arg(s) || path.canonicalize().ok() != project.canonicalize().ok()
    });
    // BaseCommand.setWorkspaces excludes the owner for Arborist commands.
    // Link.linkPkg registers only workspacePaths, even with root inclusion.
    if specs.is_empty() && selected.workspace_prefix.is_some() {
        selected.targets.retain(|(_, path)| path != project);
        selected.require_targets(args)?;
    }
    let register = specs.is_empty() || specs.iter().any(|s| path_arg(s));
    // Link.linkPkg always reifies globally. Link.linkInstall does so
    // only for missing requests, before any local links can be made.
    let global_lock_error = "ESHRINKWRAPGLOBAL: cannot generate lockfile for global packages";
    if lock_only && register {
        return Err(global_lock_error.into());
    }
    // Both Link.linkPkg and the local phase of Link.linkInstall add file:
    // directories. Existing global names do not bypass the directory policy.
    let block_directory = cfg.get("allow-directory") == Some("none");
    let disabled = r#"EALLOWDIRECTORY: Fetching packages of type "directory" have been disabled"#;
    if register && block_directory {
        return Err(disabled.into());
    }
    if register && (prefix.is_symlink() || base.is_symlink()) {
        return Err("EINVALIDLOCATION: symlink prefix".into());
    }
    let review = review::Review::new(
        &cfg,
        project,
        &base,
        &selected.targets,
        specs.is_empty(),
        strict && !ignore && !allow_all,
    )?;
    // Link.linkInstall calls reifyFinish for the local Arborist only.
    // Registering a source globally must not count as a second addition.
    let registration = specs.is_empty();
    let isolated =
        !registration && super::ci::strategy(&cfg)? == modpkg_arborist::InstallStrategy::Linked;
    let long = cfg.get("long") == Some("true");
    let show_keys = isolated && !json && (long || dry);
    let modules = if registration { &global } else { &local };
    let mut linked = BTreeMap::new();
    let mut tree_funding = None;
    let mut record = |name: String, status: Placement, dir: &Path| {
        let package = PackageJson::load(dir).ok();
        let version = package
            .as_ref()
            .and_then(|p| p.content["version"].as_str())
            .map(str::to_owned);
        let funded = package
            .as_ref()
            .is_some_and(|p| modpkg_libnpmfund::is_valid_funding(&p.content["funding"]));
        let key = if show_keys && status == Placement::Added {
            package
                .and_then(|p| modpkg_arborist::Node::new("", p.content).ok())
                .and_then(|node| node.isolated_leaf_key())
        } else {
            None
        };
        linked.entry(name).or_insert((status, version, funded, key));
    };
    if registration {
        for (_, dir) in &selected.targets {
            review.check(dir, true)?;
            check_link_requirements(dir, &cfg)?;
        }
        // A later member's occupied registration or command must be
        // detected before publishing the first workspace. Repeat the
        // checks at placement in case the prefix changes in between.
        if !dry && selected.targets.len() > 1 {
            for (_, dir) in &selected.targets {
                place(dir, &global, true, bins, true)?;
            }
        }
        batch::transaction(|changes| {
            for (_, dir) in &selected.targets {
                let (name, status) = place_tracked(dir, &global, true, mode, dry, changes)?;
                record(name, status, dir);
            }
            Ok(())
        })?;
    } else {
        let omit = cfg.omitted_dependencies();
        let fresh = project
            .join("package.json")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let mut edits = vec![];
        let mut inherited = Vec::new();
        for (_, dir) in &selected.targets {
            // A temporary file: request can still inherit the declaration
            // type from its owner when the manifest won't be persisted.
            if save || !omit.is_empty() {
                if dir.join("package.json").is_symlink() {
                    return Err("Refusing symlinked package.json".into());
                }
                let pkg = if fresh && dir == project {
                    PackageJson::create(dir)
                } else {
                    PackageJson::load(dir)?
                };
                for key in [
                    "dependencies",
                    "devDependencies",
                    "optionalDependencies",
                    "peerDependencies",
                ] {
                    if pkg.content.get(key).is_some_and(|v| !v.is_object()) {
                        return Err(format!("Invalid {key}"));
                    }
                }
                let mut edited = pkg.content.clone();
                if save {
                    super::install::normalize_bundles(&mut edited)?;
                }
                edits.push((dir, pkg, edited));
            } else if !fresh && !dir.join("package.json").is_symlink() {
                inherited.push(PackageJson::load(dir).ok());
            }
        }
        let mut plan = Vec::new();
        let mut directories = HashMap::new();
        let mut requests = HashMap::<String, Option<PackageSpec>>::new();
        for arg in specs {
            let is_path = path_arg(arg);
            let source = if arg.starts_with("file:") {
                // Link.linkInstall calls npa(a) from the invocation directory.
                // Removing the scheme alone turns file://../lib into a root path.
                let spec = npa(arg, caller).map_err(super::install::argument_error)?;
                PathBuf::from(spec.fetch_spec.ok_or("EINVALIDFILE")?)
            } else if is_path {
                // Resolve dot segments before checking a local directory, as
                // in npa(a).fetchSpec. Cancelled components need not exist.
                super::workspaces::resolved_filter(caller, arg)
            } else {
                let spec = npa(arg, project).map_err(super::install::argument_error)?;
                let name = registry_name(&spec)?.to_owned();
                if let Some(slot) = requests.get_mut(&name) {
                    // Existing globals satisfy all requests by name.
                    let Some(previous) = slot else {
                        continue;
                    };
                    // Arborist #add queues named versions and ranges in
                    // order, then resolved tags. add-rm-pkg-deps.js keeps
                    // the last selector other than "*". Different tags
                    // finish in network order, so reject that ambiguity.
                    if previous.kind == Kind::Tag {
                        if spec.kind == Kind::Tag && previous.fetch_spec != spec.fetch_spec {
                            return Err(format!("EUSAGE: conflicting link tags for {name}"));
                        }
                    } else if spec.raw_spec != "*" {
                        *previous = spec;
                    }
                    continue;
                }
                let path = global.join(&name);
                if path
                    .symlink_metadata()
                    .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
                {
                    if lock_only {
                        return Err(global_lock_error.into());
                    }
                    if prefix.is_symlink() || base.is_symlink() {
                        return Err("EINVALIDLOCATION: symlink prefix".into());
                    }
                    let dest = local.join(&name);
                    if local.is_symlink()
                        || dest.parent().is_some_and(Path::is_symlink)
                        || dest.symlink_metadata().is_ok()
                    {
                        return Err(format!("EEXIST: {}", dest.display()));
                    }
                    requests.insert(name.clone(), Some(spec));
                    plan.push((name, path, false));
                    continue;
                }
                // npm link reuses an existing global by name. A selector
                // must not upgrade it or displace a registered symlink.
                if PackageJson::load(&path)?.content["name"] != name {
                    return Err("Package name mismatch".into());
                }
                requests.insert(name, None);
                path
            };
            let canonical = if is_path {
                // npm reports the package.json read even if the directory
                // itself is absent. Validate before registering any links.
                let target = source.canonicalize().map_err(|e| {
                    use std::io::ErrorKind;
                    if !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) {
                        return e.to_string();
                    }
                    let file = source.join("package.json");
                    if e.kind() == ErrorKind::NotADirectory {
                        crate::utils::error_message::non_directory_manifest(&file)
                    } else {
                        crate::utils::error_message::missing_manifest(&file)
                    }
                })?;
                review.check(&source, true)?;
                Some(target)
            } else {
                None
            };
            review.check(&source, false)?;
            let name = place(&source, &local, false, bins, true)?;
            if let Some(canonical) = canonical {
                place(&source, &global, true, bins, true)?;
                if directories
                    .insert(name.clone(), canonical.clone())
                    .is_some_and(|old| old != canonical)
                {
                    return Err(format!("EEXIST: {}", global.join(&name).display()));
                }
            }
            plan.push((name, source, is_path));
        }

        if block_directory {
            // Preserve registry resolution failures before the local policy
            // error, without publishing a package we cannot link locally.
            for (name, _, _) in &plan {
                if let Some(Some(request)) = requests.get(name) {
                    super::global::install_for(&cfg, &base, &request.raw, true, Some(project))?;
                }
            }
            return Err(disabled.into());
        }

        // Arborist #add queues named ranges and versions synchronously.
        // Directory manifests finish later and replace that request before
        // reification. Tags also require a manifest, so their order is unknown.
        for name in directories.keys() {
            if let Some(Some(request)) = requests.get(name)
                && request.kind == Kind::Tag
            {
                let message = format!("EUSAGE: conflicting link tag and directory for {name}");
                return Err(message);
            }
        }
        plan.retain(|(name, _, is_path)| *is_path || !directories.contains_key(name));
        requests.retain(|name, _| !directories.contains_key(name));

        // Link.linkInstall resolves the global requests first. A dry run
        // never creates those registrations, but the local file: requests
        // still look for them under globalTop. Preserve resolution errors
        // from any global request before reporting the missing manifest.
        if dry && !lock_only && !base.try_exists().map_err(|e| e.to_string())? {
            return Err(super::prefix::missing_lstat(&base));
        }
        for (name, source, is_path) in &plan {
            if *is_path && directories.remove(name).is_some() {
                check_link_requirements(source, &cfg)?;
            }
        }
        if dry && !lock_only {
            for (name, _, _) in &plan {
                if let Some(Some(request)) = requests.get(name) {
                    super::global::install_for(&cfg, &base, &request.raw, true, Some(project))?;
                }
            }
            for (name, _, _) in &plan {
                let dir = global.join(name);
                if !dir.try_exists().map_err(|e| e.to_string())? {
                    let file = dir.join("package.json");
                    return Err(crate::utils::error_message::missing_manifest(&file));
                }
            }
        }

        // Resolve all existing inputs and check save targets before allowing
        // a missing registry name to publish anything under the prefix.
        for (_, dir) in &selected.targets {
            if dir != project {
                place(dir, &local, false, bins, true)?;
            }
        }
        let missing = plan
            .iter()
            .filter(|(_, _, is_path)| !dry && !is_path)
            .filter_map(|(name, _, _)| requests.get(name)?.as_ref())
            .map(|request| request.raw.as_str())
            .collect::<Vec<_>>();
        batch::install(&cfg, project, &prefix, missing, |changes| {
            // The local root is checked after global resolution. A root
            // with devEngines already passed the developer check above.
            if !fresh
                && !project.join("package.json").is_symlink()
                && let Ok(root) = PackageJson::load(project)
            {
                if root.content.get("devEngines").is_none() {
                    super::run_script::engines::check(&root.content, &cfg, true, false)?;
                }
                check_host_platform(&root.content, &cfg)?;
            }
            let mut sources = Vec::new();
            for (name, source, is_path) in plan {
                if !is_path && requests.get(&name).is_some_and(Option::is_some) {
                    review.check(&source, false)?;
                    if place(&source, &local, false, bins, true)? != name {
                        return Err("Package name mismatch".into());
                    }
                }
                for (dir, _, edited) in &mut edits {
                    super::install::save_dep(
                        edited,
                        &name,
                        file_spec(dir, &source)?.into(),
                        section,
                        &cfg,
                    );
                }
                // Omission is local. Register the global package and save
                // the declared edge even when no local link is requested.
                let omitted = !edits.is_empty()
                    && !local.join(&name).is_symlink()
                    && edits.iter().all(|(_, _, edited)| {
                        use modpkg_arborist::add_rm_pkg_deps::{self as deps, SaveType::*};
                        match deps::infer(edited, &name) {
                            Dev => omit.contains(&"dev"),
                            Optional => omit.contains(&"optional"),
                            Peer | PeerOptional => omit.contains(&"peer"),
                            Prod => false,
                        }
                    });
                use modpkg_arborist::add_rm_pkg_deps::{SaveType, infer};
                let optional = if edits.is_empty() {
                    inherited.len() == selected.targets.len()
                        && inherited.iter().all(|pkg| {
                            pkg.as_ref()
                                .is_some_and(|p| infer(&p.content, &name) == SaveType::Optional)
                        })
                } else {
                    edits
                        .iter()
                        .all(|(_, _, pkg)| infer(pkg, &name) == SaveType::Optional)
                };
                let omitted = if optional && !omitted {
                    !optional_compatible(&PackageJson::load(&source)?.content, &cfg)
                } else {
                    omitted
                };
                if !optional {
                    if omitted {
                        check_link_target(&PackageJson::load(&source)?.content, &cfg)?;
                    } else {
                        check_link_requirements(&source, &cfg)?;
                    }
                }
                sources.push(LinkInput {
                    source,
                    register: is_path,
                    omitted,
                });
            }
            let write = (save || !lock_only) && cfg.get("dry-run") != Some("true");
            let existing = local.is_dir();
            if write && existing {
                changes.snapshot_installed(project);
            }
            for (_, dir) in &selected.targets {
                if dir != project {
                    let (name, status) = place_tracked(dir, &local, false, mode, dry, changes)?;
                    record(name, status, dir);
                }
            }
            for input in &sources {
                let source = &input.source;
                if input.register {
                    place_tracked(source, &global, true, mode, dry, changes)?;
                }
                if input.omitted {
                    continue;
                }
                let (name, status) = place_tracked(source, &local, false, mode, dry, changes)?;
                record(name, status, source);
            }
            if write {
                let mut owners = Vec::new();
                if save {
                    for (dir, mut pkg, edited) in edits {
                        // PackageJson.update restores original prod/peer
                        // mirrors and policy only on disk, as in install.
                        super::install::update_manifest(&mut pkg, edited.clone())?;
                        owners.push((dir.as_path(), Some(edited)));
                        if fresh && dir == project {
                            changes.create_manifest(pkg)?;
                        } else {
                            changes.save(pkg)?;
                        }
                    }
                } else {
                    for (_, dir) in &selected.targets {
                        owners.push((dir.as_path(), None));
                    }
                }
                changes.save_links(project, &cfg, owners, &sources, save, isolated)?;
                if existing && save && !dry && cfg.get("fund") != Some("false") {
                    tree_funding = saved_funding(project, &sources, &cfg);
                }
            }
            Ok(())
        })?;
    }
    // Arborist runs the owner's hooks after committing the local tree.
    // A hook failure stops the remaining events without undoing that tree.
    let modified = linked.values().any(|v| v.0 != Placement::Kept);
    if !registration && !dry && !ignore && modified {
        let manifest = project.join("package.json");
        if manifest.symlink_metadata().is_ok_and(|m| m.is_file()) {
            let owner = PackageJson::load(project)?.content;
            let arb = super::ci::owner_script_arborist(&cfg, project)
                .with_root_script_notices(super::run_script::owner_notices(&cfg, None))
                .with_script_options(
                    super::script_env::script_env_for_selection(
                        &cfg,
                        project,
                        "link",
                        selected.workspace_prefix.is_some(),
                    ),
                    cfg.script_shell().map(Into::into),
                    cfg.get("foreground-scripts") == Some("true"),
                );
            arb.run_dependency_hooks(&owner, super::ci::options(&cfg, false))
                .map_err(|e| e.to_string())?;
        }
    }
    if cfg.get("loglevel") == Some("silent") {
        return Ok(());
    }
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
    let mut details = diff::Details::new(dry && !lock_only, long, json).with_color(color);
    let mut added = 0;
    let mut changed = 0;
    let mut funding = 0;
    // build-ideal-tree.js sorts placement tasks by English package name.
    // Both detailed output formats reverse that order during traversal.
    let mut linked: Vec<_> = linked.into_iter().collect();
    if json || long || dry {
        use modpkg_arborist::add_rm_pkg_deps::compare_names;
        linked.sort_by(|a, b| compare_names(&a.0, &b.0));
    }
    for (name, (status, version, funded, key)) in linked {
        if funded && cfg.get("fund") != Some("false") {
            funding += 1;
        }
        if status != Placement::Kept && !lock_only {
            // Under the linked strategy the physical symlink appears in
            // the detailed diff, but only real store packages are counted.
            let package = diff::Package {
                name: key.as_deref().unwrap_or(&name),
                version: version.as_deref(),
                path: &modules.join(&name),
            };
            if status == Placement::Changed {
                changed += 1;
                details.change(package, package);
            } else {
                if !isolated {
                    added += 1;
                }
                details.add(package, !isolated);
            }
        }
    }
    let funding = tree_funding.unwrap_or(funding);
    if json {
        println!("{:#}", details.report(funding));
    } else {
        for line in details.lines() {
            println!("{line}");
        }
        let elapsed = started.elapsed().as_millis();
        println!("{}", reify_output::summary(added, 0, changed, 0, elapsed));
        if let Some(message) = reify_output::funding(funding, false) {
            println!("{message}");
        }
    }
    Ok(())
}
