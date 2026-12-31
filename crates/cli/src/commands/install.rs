//! Ordinary registry dependency path for install, update and uninstall.
use super::ci::config_at;
use crate::utils::exit_handler::ExitHandler;
use modpkg_arborist::{Arborist, Error};
use modpkg_npm_package_arg::{Kind, PackageSpec, npa};
use serde_json::Value;
use std::{fs, io::Write, path::Path};

// Render only package identifiers, never arbitrary download paths or
// private credentials, query strings or fragments embedded in URLs.
fn public_tarball(url: &str) -> bool {
    let Some((name, file)) = url
        .strip_prefix("https://registry.npmjs.org/")
        .and_then(|path| path.split_once("/-/"))
    else {
        return false;
    };
    let leaf = name.rsplit('/').next().unwrap_or_default();
    modpkg_validate_npm_package_name::validate(name).valid_for_new_packages
        && file
            .strip_prefix(leaf)
            .and_then(|s| s.strip_prefix('-'))
            .and_then(|s| s.strip_suffix(".tgz"))
            .is_some_and(|version| modpkg_node_semver::valid(version).as_deref() == Some(version))
}

// pacote checks allowed source kinds before opening a root request.
pub(super) fn check_root_source(
    cfg: &modpkg_config::Config,
    spec: &PackageSpec,
) -> Result<(), String> {
    let blocked = match spec.kind {
        Kind::Directory => cfg.get("allow-directory") == Some("none"),
        Kind::File => cfg.get("allow-file") == Some("none"),
        Kind::Remote => !matches!(cfg.get("allow-remote"), Some("all" | "root")),
        Kind::Git => !matches!(cfg.get("allow-git"), Some("all" | "root")),
        _ => false,
    };
    if blocked {
        return Err(blocked_source(spec, false).to_string());
    }
    Ok(())
}

fn blocked_source(spec: &PackageSpec, non_root: bool) -> Error {
    let (code, source) = match spec.kind {
        Kind::Git => ("EALLOWGIT", "git"),
        Kind::File => ("EALLOWFILE", "file"),
        Kind::Directory => ("EALLOWDIRECTORY", "directory"),
        _ => ("EALLOWREMOTE", "remote"),
    };
    let qualifier = if non_root { " non-root" } else { "" };
    let mut message =
        format!(r#"Fetching{qualifier} packages of type "{source}" have been disabled"#);
    let github = spec
        .raw_spec
        .strip_prefix("github:")
        .unwrap_or(&spec.raw_spec);
    let (prefix, raw) = if spec.hosted == Some("github")
        && github
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/".contains(&c))
    {
        ("github:", github)
    } else if spec.kind == Kind::Remote && public_tarball(&spec.raw_spec) {
        ("", spec.raw_spec.as_str())
    } else {
        return Error::new(code, message);
    };
    let name = spec
        .name
        .as_ref()
        .map_or_else(String::new, |name| format!("{name}@"));
    message.push_str(&format!("\nRefusing to fetch \"{name}{prefix}{raw}\""));
    Error::new(code, message)
}

fn directory_argument_error(arb: &Arborist, spec: &str, error: Error) -> String {
    if error.code == "EINVALIDPACKAGEDATA" && error.message == modpkg_package_json::NO_CONTENT {
        return error.message;
    }
    if error.code == "EINVALIDLOCATION"
        && let Some((kind, path)) = arb.local_manifest_error(spec)
    {
        use std::io::ErrorKind;
        return match kind {
            ErrorKind::IsADirectory => modpkg_package_json::MANIFEST_IS_DIRECTORY.to_owned(),
            ErrorKind::NotADirectory => crate::utils::error_message::non_directory_manifest(&path),
            ErrorKind::NotFound => crate::utils::error_message::missing_manifest(&path),
            _ => error.to_string(),
        };
    }
    error.to_string()
}

pub(super) fn argument_error(error: modpkg_npm_package_arg::Error) -> String {
    // npm-package-arg assigns codes to invalid names, tags and protocols.
    // Alias errors are ordinary JS errors and have no code in JSON output.
    match error.code {
        "EINVALIDPACKAGENAME" | "EINVALIDTAGNAME" | "EUNSUPPORTEDPROTOCOL" => {
            format!("{}: {error}", error.code)
        }
        _ => error.message,
    }
}

// Arborist rejects versioned remove and update arguments before editing the tree.
pub(super) fn check_edit_arg(cmd: &str, raw: &str) -> Result<(), String> {
    let spec = npa(raw, Path::new(".")).map_err(argument_error)?;
    if spec.name.as_deref() == Some(raw) {
        return Ok(());
    }
    // Arborist uses a placeholder for removals and interpolates spec.name
    // directly for updates, including undefined on nameless file specs.
    let (code, action, fallback) = if cmd == "uninstall" {
        ("ERMARGS: Remove", "rm", "<pkg>")
    } else {
        ("EUPDATEARGS: Update", "update", "undefined")
    };
    let name = spec.name.as_deref().unwrap_or(fallback);
    Err(format!(
        "{code} arguments must only contain package names, eg:\n    mod {action} {name}"
    ))
}

pub(super) fn stage(path: &str, text: &str) -> Result<tempfile::NamedTempFile, String> {
    #[cfg(not(unix))]
    let builder = tempfile::Builder::new();
    #[cfg(unix)]
    let mut builder = tempfile::Builder::new();
    // npm creates new project files with the process umask. Existing files
    // retain their original permissions when replaced.
    #[cfg(unix)]
    if matches!(
        Path::new(path).file_name().and_then(|s| s.to_str()),
        Some("package.json" | "package-lock.json")
    ) && fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut f = builder.tempfile_in(".").map_err(|e| e.to_string())?;
    if let Ok(m) = fs::symlink_metadata(path) {
        if !m.is_file() {
            return Err(format!("Refusing to replace {path}"));
        }
        f.as_file()
            .set_permissions(m.permissions())
            .map_err(|e| e.to_string())?;
    }
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(f)
}

fn save_section<'a>(root: &Value, name: &str, requested: Option<&'a str>) -> &'a str {
    requested.unwrap_or_else(|| modpkg_arborist::add_rm_pkg_deps::infer(root, name).section())
}

pub(super) const SAVE_TYPES: [(&str, &str); 4] = [
    ("save-dev", "devDependencies"),
    ("save-optional", "optionalDependencies"),
    ("save-peer", "peerDependencies"),
    ("save-prod", "dependencies"),
];

pub(super) fn save_type(flag: &str) -> Option<(&'static str, &'static str)> {
    let key = match flag {
        "-D" => "save-dev",
        "-P" => "save-prod",
        "-O" => "save-optional",
        _ => flag
            .strip_prefix("--no-")
            .or_else(|| flag.strip_prefix("--"))?,
    };
    SAVE_TYPES.into_iter().find(|(name, _)| *name == key)
}

fn save_conflict(key: &str, previous: &str) -> String {
    format!(
        "Exit prior to config file resolving\ncause\n--{key} cannot be provided when using --{previous}"
    )
}

// npm checks exclusivity in load order, including explicit false values.
// Only the environment may defer to a different CLI save type.
pub(super) fn validate_save_types(
    cfg: &modpkg_config::Config,
    cli: Option<&'static str>,
) -> Result<(), String> {
    use modpkg_config::Source::{Builtin, Environment, Global, Project, User};

    let mut selected = cli;
    let mut apply = |source, name: &str| {
        let Some((key, _)) = SAVE_TYPES.into_iter().find(|(key, _)| *key == name) else {
            return Ok(());
        };
        if cfg.get_all_at(source, key).is_empty() {
            return Ok(());
        }
        if let Some(previous) = selected {
            if key != previous && !(source == Environment && cli.is_some()) {
                return Err(save_conflict(key, previous));
            }
        } else {
            selected = Some(key);
        }
        Ok(())
    };
    for (key, _) in SAVE_TYPES {
        apply(Environment, key)?;
    }
    for source in [Project, User, Global, Builtin] {
        for key in cfg.file_keys(source) {
            apply(source, key)?;
        }
    }
    Ok(())
}

pub(super) fn checked_save_type(
    flag: &str,
    selected: &mut Option<&'static str>,
) -> Result<Option<(&'static str, &'static str)>, String> {
    let Some((key, section)) = save_type(flag) else {
        return Ok(None);
    };
    // npm config checks exclusivity even for explicitly disabled flags.
    if let Some(previous) = *selected
        && key != previous
    {
        return Err(save_conflict(key, previous));
    }
    *selected = Some(key);
    Ok(Some((key, section)))
}

pub(super) fn save_dep(
    root: &mut Value,
    name: &str,
    value: Value,
    requested: Option<&str>,
    cfg: &modpkg_config::Config,
) {
    let bundle = cfg.get("save-bundle") == Some("true");
    let warn = !matches!(cfg.get("loglevel"), Some("silent" | "error"));
    save_dep_with_raw(root, name, value, requested, bundle, None, warn);
}

fn save_dep_with_raw(
    root: &mut Value,
    name: &str,
    value: Value,
    requested: Option<&str>,
    bundle: bool,
    raw: Option<&str>,
    warn: bool,
) {
    use modpkg_arborist::add_rm_pkg_deps::{self as deps, SaveType::*};
    let kind = match requested {
        Some("devDependencies") => Some(Dev),
        Some("optionalDependencies") => Some(Optional),
        Some("dependencies") => Some(Prod),
        Some("peerDependencies") => Some(Peer),
        _ => None,
    };
    let section = kind.unwrap_or_else(|| deps::infer(root, name)).section();
    let spec = raw.or_else(|| value.as_str()).unwrap_or("*");
    let warnings = deps::add(root, &[(name, spec)], kind, bundle);
    if warn {
        for (label, message) in warnings {
            let message = crate::utils::error_message::terminal(&message);
            eprintln!("mod warn {label} {message}");
        }
    }
    // Reify updates overlapping declarations only when a dev add would
    // otherwise leave disjoint ranges. Explicit save types choose one
    // destination, and local archives or folders have no intersecting range.
    if requested.is_none()
        && section == "devDependencies"
        && let Some(spec) = value.as_str()
    {
        for field in ["peerDependencies", "optionalDependencies"] {
            if let Some(old) = root[field][name].as_str()
                && (spec.starts_with("file:")
                    || matches!(modpkg_node_semver::intersects(spec, old), Ok(false)))
            {
                root[field][name] = value.clone();
            }
        }
    }
    let remove = match section {
        "dependencies" => Some("optionalDependencies"),
        "optionalDependencies" => Some("dependencies"),
        _ => None,
    };
    if let Some(key) = remove
        && let Some(map) = root.get_mut(key).and_then(Value::as_object_mut)
        && map.shift_remove(name).is_some()
        && map.is_empty()
    {
        root.as_object_mut().unwrap().shift_remove(key);
    }
    root[section][name] = value;
    root[section].as_object_mut().unwrap().sort_keys();
}

// A workspace link follows its current release. A validated in-project
// directory link can also have its file: declaration normalized.
fn update_provider<'a>(
    tree: &'a modpkg_arborist::Tree,
    node: &'a modpkg_arborist::Node,
) -> Option<&'a modpkg_arborist::Node> {
    let Some(target) = node.target.as_deref() else {
        return Some(node);
    };
    if target.is_empty()
        || !Path::new(target)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    tree.inventory.get(target)
}

// npm update defaults to saving only the lock. Explicit --save also
// narrows registry ranges on the selected root or workspace.
// Upstream retrieveUpdatedNodes uses the entire ideal tree. Compute the
// provider set before editing any ranges, including for --save-exact.
fn updated_providers(
    tree: &modpkg_arborist::Tree,
    names: Option<&[String]>,
) -> std::collections::HashSet<String> {
    let mut providers = std::collections::HashSet::new();
    for (loc, node) in tree.inventory.iter() {
        if loc != format!("node_modules/{}", node.name)
            || names.is_some_and(|names| !names.contains(&node.name))
        {
            continue;
        }
        let Some(provider) = update_provider(tree, node) else {
            continue;
        };
        let Some(version) = provider.version.as_deref().filter(|v| !v.is_empty()) else {
            let file = provider.package["resolved"]
                .as_str()
                .is_some_and(|s| s.starts_with("file:") && modpkg_pacote::file::archive_suffix(s));
            if node.target.is_some() || file {
                providers.insert(loc.to_owned());
            }
            continue;
        };
        let pinned = node.edges_in.iter().any(|(from, key)| {
            tree.inventory
                .get(from)
                .and_then(|owner| owner.edges_out.get(key))
                .is_some_and(|edge| {
                    modpkg_node_semver::subset_with(&edge.spec, version, Default::default())
                        .unwrap_or(false)
                })
        });
        if !pinned {
            providers.insert(loc.to_owned());
        }
    }
    providers
}

// @npmcli/package-json normalize.js optionalDedupe drops a production
// section left empty after removing duplicate optional declarations.
fn missing_save_section(pkg: &Value, field: &str) -> bool {
    let Some(entries) = pkg[field].as_object() else {
        return true;
    };
    let Some(optional) = pkg["optionalDependencies"].as_object() else {
        return false;
    };
    field == "dependencies" && entries.keys().all(|name| optional.contains_key(name))
}

// serde_json object equality ignores property order, but package-json
// also saves a sorted dependency section when its ranges are unchanged.
fn update_sections_changed(before: &Value, after: &Value) -> bool {
    DEPENDENCY_SECTIONS.into_iter().any(|field| {
        let old = before[field].as_object();
        let new = after[field].as_object();
        match (old, new) {
            (Some(old), Some(new)) => old.iter().ne(new.iter()),
            (None, None) => false,
            _ => true,
        }
    })
}

fn save_updates(
    tree: &mut modpkg_arborist::Tree,
    location: &str,
    pkg: &mut modpkg_package_json::PackageJson,
    providers: &std::collections::HashSet<String>,
    prefix: &str,
    requested: Option<&str>,
) -> Result<bool, String> {
    use modpkg_arborist::EdgeType;
    let Some(mut node) = tree.inventory.get(location).cloned() else {
        return Ok(false);
    };
    let mut original = None;
    let missing = requested.is_some_and(|field| missing_save_section(&pkg.content, field));
    let prefix = (!prefix.is_empty()).then_some(prefix);
    for edge in node.edges_out.values_mut() {
        if edge.override_key.is_some() || edge.to.as_ref().is_none_or(|to| !providers.contains(to))
        {
            continue;
        }
        let Some(child) = edge.to.as_deref().and_then(|to| tree.inventory.get(to)) else {
            continue;
        };
        let directory = child.target.is_some() && !tree.is_workspace(child);
        let target = child.target.as_deref();
        let Some(child) = update_provider(tree, child) else {
            continue;
        };
        let section = match edge.kind {
            EdgeType::Prod => Some("dependencies"),
            EdgeType::Dev => Some("devDependencies"),
            EdgeType::Optional => Some("optionalDependencies"),
            EdgeType::Peer | EdgeType::PeerOptional => Some("peerDependencies"),
            EdgeType::Workspace => None,
        };
        let mut local = section.is_none();
        let range = if let Some(section) = section {
            let Some(spec) = pkg.content[section][&edge.name].as_str() else {
                continue;
            };
            let Ok(arg) = modpkg_npm_package_arg::resolve(Some(&edge.name), spec, Path::new("."))
            else {
                continue;
            };
            if directory || arg.kind == Kind::File {
                // Never change the destination or rebase a workspace's
                // relative request against the project root.
                let Some(saved) = arg.save_spec else {
                    continue;
                };
                let matches = match arg.kind {
                    Kind::Directory => saved.strip_prefix("file:") == target,
                    Kind::File => !directory && child.package["resolved"] == saved,
                    _ => false,
                };
                if !location.is_empty() || !matches {
                    continue;
                }
                local = true;
                saved
            } else {
                // Retain npm: only when the installed name differs from its slot.
                if !matches!(arg.kind, Kind::Tag | Kind::Range | Kind::Alias) {
                    continue;
                }
                Arborist::saved_spec(&edge.name, &arg, &child.package, prefix)
            }
        } else {
            // Even an undeclared, automatic workspace edge marks its
            // owner for normalization. Only explicit save types add keys.
            match child.version.as_deref() {
                Some(version) if !version.is_empty() => {
                    format!("{}{version}", prefix.unwrap_or_default())
                }
                _ => "*".to_owned(),
            }
        };
        // reify.js updateNodes saves every existing declaration. A dev
        // dependency preserves overlapping peer and optional ranges.
        let dev = pkg.content["devDependencies"][&edge.name].is_string();
        if missing {
            let name = &edge.name;
            let message = format!("Cannot set properties of undefined (setting '{name}')");
            return Err(message);
        }
        original.get_or_insert_with(|| pkg.content.clone());
        let optional = "optionalDependencies";
        if requested == Some("dependencies") && pkg.content[optional].get(&edge.name).is_some() {
            for owner in [&mut pkg.content, &mut node.package] {
                if let Some(map) = owner.get_mut(optional).and_then(Value::as_object_mut) {
                    map.shift_remove(&edge.name);
                }
            }
        }
        for (_, field) in SAVE_TYPES {
            if let Some(only) = requested {
                if only != field {
                    continue;
                }
            } else {
                let Some(old) = pkg.content[field][&edge.name].as_str() else {
                    continue;
                };
                if dev
                    && !local
                    && matches!(field, "peerDependencies" | "optionalDependencies")
                    && !matches!(modpkg_node_semver::intersects(&range, old), Ok(false))
                {
                    continue;
                }
            }
            if pkg.content[field][&edge.name].as_str() == Some(range.as_str()) {
                continue;
            }
            pkg.content[field][&edge.name] = range.clone().into();
            node.package[field][&edge.name] = range.clone().into();
            if Some(field) == section {
                edge.raw_spec.clone_from(&range);
                edge.spec.clone_from(&range);
            }
        }
    }
    let Some(original) = original else {
        return Ok(false);
    };
    // The public lock records the ideal declarations. package-json then
    // restores a mirrored prod entry from its peer for the manifest only.
    modpkg_package_json::update_dependencies(&mut pkg.content, &original, &node.package);
    // Only owners included in updatedTrees receive the normalized bundle
    // list on disk. This applies even when their saved ranges did not change.
    let key = "bundleDependencies";
    if let Some(bundle) = node.package.get(key) {
        pkg.content[key] = bundle.clone();
    }
    tree.inventory.add(node);
    tree.refresh_workspace_ranges(location);
    let changed = original.get(key) != pkg.content.get(key);
    Ok(changed || update_sections_changed(&original, &pkg.content))
}

// reify.js updates just the dependency fields against the original manifest.
// package-json uses that original to restore prod/peer mirrors on disk.
pub(super) fn update_manifest(
    pkg: &mut modpkg_package_json::PackageJson,
    mut root: Value,
) -> Result<(), String> {
    let mut changes = serde_json::json!({});
    for section in DEPENDENCY_SECTIONS {
        changes[section] = root
            .get_mut(section)
            .map(Value::take)
            .unwrap_or_else(|| serde_json::json!({}));
    }
    let key = "bundleDependencies";
    if let Some(bundle) = root.get_mut(key) {
        changes[key] = bundle.take();
    } else if let Some(fields) = pkg.content.as_object_mut() {
        fields.shift_remove(key);
    }
    pkg.update(&changes)
}

// npm normalizes bundle declarations while reading the tree, before
// applying requests. A true flag expands to the original dependencies.
pub(super) fn normalize_bundles(root: &mut Value) -> Result<(), String> {
    if root.get("bundleDependencies").is_some() || root.get("bundledDependencies").is_some() {
        let mut pkg = modpkg_package_json::PackageJson::default();
        std::mem::swap(&mut pkg.content, root);
        pkg.normalize_steps(&["bundledDependencies", "bundleDependencies"], None)?;
        *root = pkg.content;
    }
    Ok(())
}

const DEPENDENCY_SECTIONS: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];

// A bare install already loaded the root after any preinstall bootstrap.
// Never carry this snapshot into a later reify or reuse it for members.
fn edit_target(
    dir: &Path,
    location: &str,
    fresh: bool,
    root_install: Option<&Value>,
) -> Result<Option<modpkg_package_json::PackageJson>, String> {
    let validate = |content: &Value| {
        for section in DEPENDENCY_SECTIONS {
            if content.get(section).is_some_and(|v| !v.is_object()) {
                return Err(format!("EINVALIDPACKAGEDATA: {section}"));
            }
        }
        Ok(())
    };
    if location.is_empty()
        && let Some(root) = root_install
    {
        validate(root)?;
        return Ok(None);
    }
    let pkg = if fresh && location.is_empty() {
        modpkg_package_json::PackageJson::create(dir)
    } else {
        modpkg_package_json::PackageJson::load(dir)?
    };
    validate(&pkg.content)?;
    Ok(Some(pkg))
}

// npm/cli lib/utils/reify-output.js reports the ideal inventory even
// without a physical diff. Keep output buffered until owner hooks finish.
pub(super) fn lock_only_report(
    cfg: &modpkg_config::Config,
    tree: &modpkg_arborist::Tree,
    started: std::time::Instant,
) -> Result<String, String> {
    use crate::utils::reify_output;

    if cfg.get("loglevel") == Some("silent") {
        return Ok(String::new());
    }
    let funding = super::ci::funding_count(cfg, tree)?;
    if cfg.get("json") == Some("true") {
        let mut summary = reify_output::json_summary(vec![], vec![], vec![], 0, funding, None);
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        reify_output::include_scripts(&mut summary, &tree.unreviewed_scripts, &cwd);
        return Ok(format!("{summary:#}\n"));
    }
    let mut report = reify_output::summary(0, 0, 0, 0, started.elapsed().as_millis());
    report.push('\n');
    if let Some(message) = reify_output::funding(funding, false) {
        report.push_str(&message);
        report.push('\n');
    }
    Ok(report)
}

fn lock_only_install_report(
    cfg: &modpkg_config::Config,
    tree: &modpkg_arborist::Tree,
    started: std::time::Instant,
) -> Result<super::ci::InstallReport, String> {
    use crate::utils::reify_output;

    let stdout = lock_only_report(cfg, tree, started)?;
    let mut script_warnings = Vec::new();
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        script_warnings = reify_output::workspace::workspace_script_warnings(Some(tree), &cwd);
        if cfg.get("json") != Some("true")
            && let Some(message) = reify_output::warning(&tree.unreviewed_scripts, false)
        {
            script_warnings.push(message);
        }
    }
    Ok(super::ci::InstallReport {
        stdout,
        script_warnings,
    })
}

pub fn install(cmd: &str, args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    install_with_config(cmd, args, None, Some(exit)).map(drop)
}

// The following test command inherits the resolved lifecycle policy.
pub(super) fn install_with_config(
    script_command: &str,
    args: &[String],
    history: Option<&super::run_script::NoticeHistory>,
    exit: Option<&mut ExitHandler>,
) -> Result<modpkg_config::Config, String> {
    let started = std::time::Instant::now();
    let cmd = match script_command {
        "install-test" => "install",
        other => other,
    };
    let mut flags = Vec::new();
    let mut missing_choice = None;
    let mut specs = Vec::new();
    let mut requested = None;
    let mut save_flag = None;
    let mut bundle = None;
    let mut save = None;
    let mut exact = None;
    let missing = crate::utils::cmd_list::missing_install_prefix();
    let mut selection = if let Some(path) = missing {
        super::workspaces::select_at(args, false, path.to_owned(), path)?
    } else {
        super::workspaces::select_implicit(args)?
    };
    // Workspace edits target the selected manifest, but the lockfile and
    // dependency tree belong to the root project.
    let ignored_config = selection.ignored_config();
    if missing.is_none() {
        selection.enter_install_root()?;
    }
    let mut it = selection.args.iter().peekable();
    while let Some(a) = it.next() {
        if a == "--" {
            specs.extend(it.cloned());
            break;
        }
        let (flag, value) = a
            .split_once('=')
            .map_or((a.as_str(), None), |(k, v)| (k, Some(v)));
        // nopt splits --save-dev=./dir into a boolean and a request.
        // Dropping the request would run owner hooks as a bare install.
        let mut save_boolean = || {
            let enabled = match value {
                Some("false") => false,
                Some("true" | "") => true,
                Some(raw) if raw.starts_with('-') && raw != "-" => {
                    return Err(format!("EUSAGE: invalid boolean for {flag}"));
                }
                Some(raw) => {
                    specs.push(raw.to_owned());
                    true
                }
                None => it
                    .next_if(|arg| matches!(arg.as_str(), "true" | "false"))
                    .is_none_or(|v| v == "true"),
            };
            Ok(enabled != flag.starts_with("--no-"))
        };
        if matches!(flag, "--save-bundle" | "--no-save-bundle" | "-B") {
            bundle = Some(save_boolean()?);
            continue;
        }
        if let Some((key, section)) = checked_save_type(flag, &mut save_flag)? {
            let enabled = save_boolean()?;
            flags.push(format!("--{key}={enabled}"));
            requested = enabled.then_some(section);
            continue;
        }
        // nopt accepts both --flag=false and --flag false. Apply the
        // last explicit setting before consulting .npmrc defaults.
        let target = match flag {
            "--save" | "--no-save" | "-S" => Some(&mut save),
            "--save-exact" | "--no-save-exact" | "-E" => Some(&mut exact),
            _ => None,
        };
        if let Some(option) = target {
            *option = Some(save_boolean()?);
            continue;
        }
        match a.as_str() {
            flag if crate::utils::cmd_list::install_choice(flag)
                && it.peek().is_none_or(|v| *v == "--") =>
            {
                // Keep a bare choice after any normalized save switches.
                // Otherwise it could consume one of those as its operand.
                missing_choice = Some(a.clone());
            }
            flag if super::ci::takes_value(flag) => {
                flags.push(a.clone());
                flags.push(it.next().ok_or("EUSAGE: expected value")?.clone())
            }
            s if s != "-" && s.starts_with('-') => flags.push(a.clone()),
            _ => specs.push(a.clone()),
        }
    }
    // Retain explicit values for lifecycle children and for config
    // flattening alongside a save-prefix supplied by a lower layer.
    for (key, value) in [
        ("save", save),
        ("save-exact", exact),
        ("save-bundle", bundle),
    ] {
        if let Some(enabled) = value {
            flags.push(format!("--{key}={enabled}"));
        }
    }
    flags.extend(missing_choice);
    let config_root = missing.unwrap_or(Path::new("."));
    let cfg = if cmd == "init" {
        super::ci::workspace_update_config(&flags, config_root)?
    } else {
        config_at(&flags, config_root)?
    };
    if let Some(exit) = exit {
        exit.configure_output(&cfg);
    }
    super::workspaces::report_ignored_config(&cfg, ignored_config);
    // Workspace init already reported the invoking command's settings.
    if cmd != "init" {
        crate::base_cmd::warn_force(&cfg);
        super::script_env::report_legacy(&cfg, &flags);
    }
    // npm compares path.resolve(arg) to the installation prefix before
    // deciding whether to run root scripts. Keep the original cwd as the
    // operand base after workspace discovery or an explicit --prefix.
    if cmd == "install" && !specs.is_empty() {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let base = crate::utils::cmd_list::invocation_directory().unwrap_or(&cwd);
        let prefix = missing.unwrap_or(&cwd);
        specs.retain(|arg| super::workspaces::resolved_filter(base, arg) != prefix);
    }
    let run_root = cmd == "install" && specs.is_empty();
    let run_hooks = run_root && cfg.get("ignore-scripts") != Some("true");
    // npm.js checks devEngines before command-specific errors. Keep the
    // manifest (including any read error) for normal processing below.
    // Never read the caller's package for a missing explicit prefix.
    let loaded = if missing.is_none() {
        let root = fs::canonicalize(".").map_err(|e| e.to_string())?;
        let package = if run_hooks {
            super::pkg::load_for_normalize(&root)
        } else {
            super::pkg::load_manifest(&root, false)
        };
        // Workspace init already checked the owner before writing members.
        if cmd != "init"
            && let Ok(pkg) = &package
            && pkg.content.get("devEngines").is_some()
        {
            super::run_script::check_script_developer(&pkg.content, &cfg, script_command)?;
        }
        Some((root, package))
    } else {
        None
    };
    // npm loads and validates configuration before uninstall checks its
    // arguments, but a missing operand must still precede any project edit.
    if cmd == "uninstall" && specs.is_empty() {
        return Err("Must provide a package name to remove".into());
    }
    // An explicit CLI selection (including false) takes precedence over
    // mutually exclusive environment settings after config validation.
    if save_flag.is_none() {
        requested = SAVE_TYPES
            .into_iter()
            .find_map(|(key, section)| (cfg.get(key) == Some("true")).then_some(section));
    }
    // update.js warns before resolving script policy or validating requests.
    warn_update_depth(cmd, &cfg);
    crate::utils::resolve_allow_scripts::check_project(&cfg)?;
    let bundle = bundle.unwrap_or(cfg.get("save-bundle") == Some("true"));
    let warn = !matches!(cfg.get("loglevel"), Some("silent" | "error"));
    let save_request = |root: &mut Value, name: &str, value: Value, raw: Option<&str>| {
        save_dep_with_raw(root, name, value, requested, bundle, raw, warn);
    };
    if matches!(cmd, "uninstall" | "update") {
        for spec in &specs {
            check_edit_arg(cmd, spec)?;
        }
    }
    let persist = save.unwrap_or(cfg.get("save") != Some("false"));
    let save_prefix = cfg.flat_save_prefix();
    let lock_only = cfg.get("package-lock-only") == Some("true");
    let use_lock = lock_only || cfg.get("package-lock") != Some("false");
    if let Some(prefix) = missing {
        // npm invokes preinstall before Arborist may create the prefix.
        // run-script normalizes package.json even when no hook is defined.
        if run_hooks {
            return Err(crate::utils::error_message::missing_manifest(
                &prefix.join("package.json"),
            ));
        }
        if lock_only || cfg.get("dry-run") == Some("true") {
            return Err(super::prefix::missing_lstat(prefix));
        }
        fs::create_dir_all(prefix).map_err(|e| e.to_string())?;
        crate::utils::cmd_list::change_directory(prefix).map_err(|e| e.to_string())?;
    }
    let (project, package) = match loaded {
        Some((root, package)) => (root, Some(package)),
        None => (fs::canonicalize(".").map_err(|e| e.to_string())?, None),
    };
    // Arborist can start from an empty root when package.json is
    // missing. A bare install with enabled owner hooks still needs it.
    let fresh = (cmd == "update"
        || matches!(cmd, "install" | "uninstall") && !specs.is_empty()
        || run_root && !run_hooks)
        && project
            .join("package.json")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let mut project_manifest = if fresh {
        serde_json::json!({})
    } else {
        package
            .unwrap_or_else(|| super::pkg::load_manifest(&project, false))?
            .content
    };
    if let Some(configured) = selection.configured_targets(args, &cfg)? {
        let owner = configured
            .workspace_prefix
            .as_deref()
            .ok_or("No workspaces found!")?;
        if owner.canonicalize().map_err(|e| e.to_string())? != project {
            return Err("EWORKSPACES: run from the project root".into());
        }
        selection = configured;
    }
    selection.require_workspace_member(args, &cfg)?;
    // install.js runs preinstall before loading the ideal tree, so the
    // owner can generate local dependencies. The remaining hooks run only
    // after successful reification and publication of any lockfile.
    let owner_hooks = if run_hooks {
        // run-script normalizes the owner even when there is no preinstall
        // command. Preserve ID coercion errors on the no-script fast path.
        modpkg_package_json::check_id_fields(&project_manifest)?;
        let selected = selection.workspace_prefix.is_some();
        let scripts =
            super::ci::script_arborist_for_selection(&cfg, script_command, history, selected)?;
        let options = super::ci::options(&cfg, true);
        let preinstall = project_manifest["scripts"]["preinstall"]
            .as_str()
            .is_some_and(|command| !command.is_empty());
        // run-script also normalizes bin declarations on a missing event.
        if preinstall
            || !project_manifest["bin"].is_null()
            || !project_manifest["directories"]["bin"].is_null()
        {
            scripts
                .run_root_preinstall(options)
                .map_err(|e| e.to_string())?;
        }
        if preinstall {
            // npm.js checks devEngines once before dispatch. Arborist
            // sees the refreshed manifest, but developer requirements
            // introduced by the bootstrap apply on the next invocation.
            project_manifest = modpkg_package_json::PackageJson::load(&project)?.content;
        }
        Some((scripts, options))
    } else {
        None
    };
    if run_root {
        normalize_bundles(&mut project_manifest)?;
    }
    let lock_version = super::ci::lockfile_version(&cfg)?;
    let members = if project_manifest.get("workspaces").is_some() {
        modpkg_map_workspaces::map_workspaces(&project_manifest, &project, &[])
            .map_err(|e| format!("{}: {}", e.code, e))?
    } else {
        Default::default()
    };
    let scope = (!members.is_empty())
        .then(|| selection.configured_scope(args, &cfg))
        .transpose()?;
    // A project-wide update visits each declared workspace. A named update
    // can target a dependency found exclusively in a member manifest.
    let project_update = cmd == "update"
        && scope.as_ref().is_some_and(|s| !s.filtered())
        && selection.workspace_prefix.is_none();
    if project_update {
        selection.targets.extend(
            members
                .iter()
                .filter(|(_, dir)| **dir != project)
                .map(|(name, dir)| (Some(name.clone()), dir.clone())),
        );
    }
    let include_root = project_update
        || selection
            .targets
            .iter()
            .any(|(_, dir)| Some(dir) == selection.workspace_prefix.as_ref());
    let mut arb = Arborist::new(".")
        .with_allow_unused_patches(
            modpkg_cli::cli_only_flag::patch_relax_opts(&cfg).allow_unused_patches == Some(true),
        )
        .with_workspace_root(include_root)
        .with_save(persist || !run_root)
        .with_yarn_hints(use_lock && cmd != "update")
        .with_install_links(cfg.get("install-links") == Some("true"))
        .with_install_strategy(super::ci::strategy(&cfg)?)
        .with_omit_registry_resolved(cfg.get("omit-lockfile-registry-resolved") == Some("true"))
        .with_prefer_dedupe(cfg.get("prefer-dedupe") == Some("true"))
        .with_strict_peer_deps(super::ci::strict_peers(&cfg))
        .with_force_peer_deps(cfg.get("force") == Some("true"))
        .with_legacy_peer_deps(cfg.get("legacy-peer-deps") == Some("true"));
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        arb = arb.with_legacy_warnings(lock_version, super::ci::warn_legacy_lock);
    }
    let finish_owner_hooks = |report: super::ci::InstallReport| -> Result<(), String> {
        if let Some((scripts, options)) = owner_hooks {
            scripts
                .run_root_postinstall(options)
                .map_err(|e| e.to_string())?;
        }
        if !report.stdout.is_empty() {
            print!("{}", report.stdout);
        }
        for message in report.script_warnings {
            eprintln!("mod warn install-scripts {message}");
        }
        Ok(())
    };
    let loading = modpkg_arborist::timing::start_load_trees();
    let previous = if !use_lock {
        None
    } else {
        match fs::read("package-lock.json") {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        }
    };
    // Only an explicit root request can authorize a sibling named by a
    // prior lock. Never derive this permission from the snapshot itself.
    if previous.is_some()
        && cmd == "install"
        && cfg.get("allow-directory") != Some("none")
        && selection.targets.iter().any(|(member, _)| member.is_none())
    {
        for raw in specs.iter().filter(|s| s.starts_with("file:../")) {
            let arg = npa(raw, Path::new(".")).map_err(argument_error)?;
            if arg.kind == Kind::Directory {
                arb.authorize_directory(&arg.raw_spec)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let mut deferred = Vec::new();
    let (lock, reference) = match previous.as_deref() {
        Some(bytes) => {
            let (tree, source) = match arb.load_install_snapshot(bytes) {
                Ok(snapshot) => snapshot,
                Err(err)
                    if err.code == "EINVALIDLOCK"
                        && run_root
                        && persist
                        && !lock_only
                        && lock_version.is_none_or(|v| v == 2)
                        && cfg.get("dry-run") != Some("true") =>
                {
                    let (tree, source, names) = arb
                        .recover_install_snapshot(bytes, &project_manifest)
                        .ok_or_else(|| err.to_string())?;
                    deferred = names;
                    (tree, source)
                }
                Err(err) => return Err(err.to_string()),
            };
            (Some(tree), Some(source))
        }
        // Omitted workspace dev dependencies still participate in resolution.
        // Reuse matching installed versions even before workspace links exist.
        None if run_root
            && use_lock
            && !lock_only
            && (members.is_empty() || super::ci::options(&cfg, false).omit.dev) =>
        {
            (
                arb.unlocked_install_base().map_err(|e| e.to_string())?,
                None,
            )
        }
        None => (None, None),
    };
    let mut report = super::ci::InstallReport::default();
    let reify = |cfg: &modpkg_config::Config, ideal| {
        use super::ci::RootScripts;
        let hooks = if run_root {
            RootScripts::Install(&mut report)
        } else {
            RootScripts::Disabled
        };
        super::ci::reify_selected(
            cfg,
            ideal,
            hooks,
            false,
            script_command,
            scope,
            reference.as_ref(),
        )
    };
    if cfg.get("allow-directory") == Some("none") {
        arb = arb.with_locked_directories(lock.as_ref());
    } else if cfg.get("allow-directory") == Some("root") {
        arb = arb.with_root_directories(lock.as_ref());
    }
    let preparing = if run_root {
        None
    } else {
        modpkg_arborist::timing::start_user_requests()
    };
    let mut updates = Vec::new();
    let mut selected = std::collections::HashMap::new();
    let mut edits = Vec::new();
    let mut lock_copies = Vec::new();
    let mut update_targets = Vec::new();
    let save_update = cmd == "update"
        && save.unwrap_or_else(|| {
            cfg.get("save") == Some("true")
                && cfg.source("save") != Some(modpkg_config::Source::Default)
        });
    for (member, dir) in selection.targets {
        let dir = if member.is_some() {
            fs::canonicalize(dir).map_err(|e| e.to_string())?
        } else {
            project.clone()
        };
        let location = dir
            .strip_prefix(&project)
            .map_err(|_| "EWORKSPACES: run from the project root")?
            .to_str()
            .ok_or("Invalid workspace path")?
            .replace('\\', "/");
        let snapshot = run_root.then_some(&project_manifest);
        let Some(mut pkg) = edit_target(&dir, &location, fresh, snapshot)? else {
            continue;
        };
        let mut root = pkg.content.clone();
        normalize_bundles(&mut root)?;
        let mut optional_copies = Vec::new();
        if cmd == "update" && specs.is_empty() {
            for section in DEPENDENCY_SECTIONS {
                if let Some(map) = root[section].as_object() {
                    updates.extend(map.keys().cloned())
                }
            }
        }
        for spec in specs.iter().cloned() {
            let caller = crate::utils::cmd_list::invocation_directory();
            let base = caller.unwrap_or(Path::new("."));
            let mut arg = npa(&spec, base).map_err(argument_error)?;
            // Arborist #add resolves CLI paths against the invoking cwd.
            // Rebase in-project requests before applying the existing local
            // package and archive validation and saving per-consumer specs.
            if cmd == "install"
                && matches!(arg.kind, Kind::Directory | Kind::File)
                && caller.is_some()
                && !arg.raw_spec.starts_with("file:../")
                && let Some(fetch) = arg.fetch_spec.as_deref()
            {
                let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
                if base != cwd
                    && let Ok(path) = Path::new(fetch).strip_prefix(&cwd)
                    && !path.as_os_str().is_empty()
                {
                    let path = path.to_str().ok_or("Invalid local dependency path")?;
                    arg.raw_spec = format!("file:{}", path.replace('\\', "/"));
                }
            }
            if cmd == "install" && matches!(arg.kind, Kind::Git | Kind::Remote) {
                // Arborist #add looks up an unnamed package before buildDeps
                // places the workspace links. Named requests skip that lookup.
                let policy = if arg.kind == Kind::Git {
                    "allow-git"
                } else {
                    "allow-remote"
                };
                if !location.is_empty()
                    && arg.name.is_none()
                    && cfg.get(policy) == Some("root")
                    && cfg.get("install-strategy") != Some("linked")
                    && !lock.as_ref().map_or_else(
                        || {
                            member.as_deref().is_some_and(|name| {
                                let link = project.join("node_modules").join(name);
                                members.get(name).is_some_and(|target| target == &dir)
                                    && link.is_symlink()
                                    && link.canonicalize().is_ok_and(|target| target == dir)
                            })
                        },
                        |tree| {
                            tree.inventory
                                .get(&location)
                                .is_some_and(|owner| tree.is_workspace(owner))
                        },
                    )
                {
                    return Err(blocked_source(&arg, true).to_string());
                }
                if !matches!(cfg.get(policy), Some("root" | "all")) {
                    return Err(blocked_source(&arg, false).to_string());
                }
                let manifest = if arg.kind == Kind::Remote {
                    modpkg_pacote::remote::manifest(&cfg, &arg)?
                } else {
                    modpkg_pacote::git::manifest(&cfg, &arg)?
                };
                let name = arg.name.unwrap_or(
                    manifest["name"]
                        .as_str()
                        .ok_or("Missing package name")?
                        .to_owned(),
                );
                if arg.kind == Kind::Remote
                    && save_section(&root, &name, requested) == "optionalDependencies"
                {
                    optional_copies.push((name.clone(), arg.raw_spec.clone()));
                }
                save_request(&mut root, &name, arg.raw_spec.into(), None);
                selected.insert((location.clone(), name.clone()), manifest);
                updates.push(name);
                continue;
            }
            let mut save_local = |root: &mut Value, name: &str, relative: &str| {
                let spec = format!("file:{relative}");
                if save_section(root, name, requested) == "optionalDependencies" {
                    optional_copies.push((name.to_owned(), spec.clone()));
                }
                save_request(root, name, spec.into(), None);
            };
            if cmd == "install" && arg.kind == Kind::File {
                if cfg.get("allow-file") == Some("none")
                    || (!location.is_empty() && cfg.get("allow-file").unwrap_or("all") != "all")
                {
                    return Err(super::ci::blocked_file(&cfg).to_string());
                }
                let manifest = modpkg_pacote::file::dependency_manifest(
                    Path::new("."),
                    &arg.raw_spec,
                    arg.name.as_deref(),
                )?;
                // A named local request changes the dependency key, not
                // the name stored in the package or its lockfile metadata.
                let name = arg
                    .name
                    .or_else(|| manifest["name"].as_str().map(str::to_owned))
                    .ok_or("Missing name in tarball")?;
                // Arborist resolves an explicit file from the invocation
                // directory. Save the request relative to its consumer but
                // retain the project-relative resolved path in the lock.
                let resolved = manifest["resolved"]
                    .as_str()
                    .and_then(|raw| raw.strip_prefix("file:"))
                    .ok_or("Missing tarball path")?;
                let relative = modpkg_npm_package_arg::relative(&dir, &project.join(resolved));
                let relative = relative
                    .to_str()
                    .ok_or("Invalid tarball path")?
                    .replace('\\', "/");
                save_local(&mut root, &name, &relative);
                selected.insert((location.clone(), name.clone()), manifest);
                updates.push(name);
                continue;
            }
            if cmd == "install" && arg.kind == Kind::Directory {
                if cfg.get("allow-directory") == Some("none") {
                    return Err(r#"EALLOWDIRECTORY: Fetching packages of type "directory" have been disabled"#.into());
                }
                let spec = if location.is_empty() && arg.raw_spec.starts_with("file:") {
                    arb.authorize_directory(&arg.raw_spec)
                        .map_err(|e| directory_argument_error(&arb, &arg.raw_spec, e))?
                } else {
                    arg.raw_spec.clone()
                };
                let (target, manifest) = arb
                    .local_package(&spec)
                    .map_err(|e| directory_argument_error(&arb, &spec, e))?;
                let package_name = manifest
                    .get("name")
                    .map_or(arg.name.as_deref(), Value::as_str)
                    .ok_or("Missing name in local package")?;
                let name = arg.name.as_deref().unwrap_or(package_name);
                let relative = if location.is_empty() {
                    target
                } else {
                    // local_package validates in-project paths. A declared
                    // workspace with this name must still be the exact target.
                    if location == target
                        || target.is_empty()
                        || !Path::new(&target)
                            .components()
                            .all(|c| matches!(c, std::path::Component::Normal(_)))
                    {
                        return Err("EINVALIDLOCATION: expected another local package".into());
                    }
                    for key in std::iter::once(package_name).chain(arg.name.as_deref()) {
                        if let Some(member) = members.get(key)
                            && member.canonicalize().map_err(|e| e.to_string())?
                                != project.join(&target)
                        {
                            return Err("EINVALIDLOCATION: conflicting workspace target".into());
                        }
                    }
                    modpkg_npm_package_arg::relative(&dir, &project.join(&target))
                        .to_str()
                        .ok_or("Invalid local directory path")?
                        .replace('\\', "/")
                };
                save_local(&mut root, name, &relative);
                continue;
            }
            // A bare add or explicit wildcard uses the spec already declared
            // in its destination section. A new tag or range replaces it.
            let existing = if cmd == "install"
                && arg.raw_spec == "*"
                && let Some(name) = arg.name.as_deref()
                && let Some(raw) = root[save_section(&root, name, requested)][name].as_str()
                && !raw.is_empty()
            {
                Some(
                    modpkg_npm_package_arg::resolve(Some(name), raw, &dir)
                        .map_err(|e| e.to_string())?,
                )
            } else {
                None
            };
            let inherited = existing.is_some();
            let mut arg = if let Some(previous) = existing {
                if previous.registry != Some(true) {
                    // Keep local paths and git sources with Arborist instead
                    // of querying the registry under their installation name.
                    // Match npm's file: spelling without collapsing any
                    // parent components before the usual path checks.
                    if matches!(previous.kind, Kind::File | Kind::Directory)
                        && let Some(name) = previous.name.as_deref()
                        && let Some(path) = previous
                            .raw_spec
                            .strip_prefix("file:./")
                            .or_else(|| previous.raw_spec.strip_prefix("./"))
                            .or_else(|| {
                                previous.raw_spec.strip_prefix("file:").filter(|_| {
                                    save_section(&root, name, requested) == "optionalDependencies"
                                })
                            })
                        && !path.is_empty()
                    {
                        save_local(&mut root, name, path);
                    } else if previous.kind == Kind::Remote
                        && let Some(name) = previous.name.as_deref()
                        && save_section(&root, name, requested) == "optionalDependencies"
                    {
                        optional_copies.push((name.to_owned(), previous.raw_spec));
                    }
                    continue;
                }
                previous
            } else {
                arg
            };
            let name = arg.name.take().ok_or("EUSAGE: expected package name")?;
            if !matches!(
                arg.kind,
                Kind::Range | Kind::Version | Kind::Tag | Kind::Alias
            ) {
                return Err("ENOTSUP: only registry specs supported".into());
            }
            if cmd == "uninstall" {
                arb = arb.with_removal(&name);
                modpkg_arborist::add_rm_pkg_deps::rm(&mut root, &[name.as_str()]);
            } else if cmd == "update" {
                updates.push(name)
            } else {
                let wanted = if spec == name && !inherited {
                    cfg.get("tag").unwrap_or("latest")
                } else {
                    &arg.raw_spec
                };
                let local = members
                    .get(&name)
                    .map(|path| modpkg_package_json::PackageJson::load(path))
                    .transpose()?
                    .map(|p| p.content)
                    .filter(|p| {
                        p["version"].as_str().is_some_and(|v| {
                            spec == name && !inherited || modpkg_node_semver::satisfies(v, wanted)
                        })
                    });
                let use_local = local.is_some();
                let manifest = if let Some(package) = local {
                    package
                } else {
                    modpkg_pacote::registry::manifest(&cfg, &name, wanted)?
                };
                let version = manifest["version"].as_str().ok_or("missing version")?;
                let prefix = (!save_prefix.is_empty()).then_some(save_prefix);
                let save = Arborist::saved_spec(&name, &arg, &manifest, prefix);
                // npm records the initial request separately from its
                // final narrowed range for optional and dev+peer overlaps.
                let section = save_section(&root, &name, requested);
                let raw = if arg.kind == Kind::Tag && !inherited {
                    version
                } else {
                    &arg.raw_spec
                };
                if section == "optionalDependencies" {
                    // An explicit save type narrows only the optional entry.
                    // Inference narrows both declarations during reification.
                    let copy = if requested.is_some() { raw } else { &save };
                    optional_copies.push((name.clone(), copy.to_owned()));
                }
                save_request(&mut root, &name, save.into(), Some(raw));
                if use_local {
                    continue;
                }
                selected.insert((location.clone(), name.clone()), manifest);
                updates.push(name);
            }
        }
        let mut tree_manifest = root.clone();
        for (name, spec) in optional_copies {
            // Compatibility copy for older npm versions. Only the lock
            // carries this field, never the saved package.json.
            tree_manifest["dependencies"][&name] = spec.clone().into();
            lock_copies.push((location.clone(), name, spec));
        }
        if location.is_empty() {
            project_manifest = tree_manifest;
        } else {
            arb = arb
                .with_workspace_manifest(&dir, tree_manifest)
                .map_err(|e| e.to_string())?;
        }
        if run_root || cmd == "update" {
            if save_update {
                update_targets.push((location, pkg));
            }
            continue;
        }
        // Every explicit removal marks its owner for saving, including
        // absent names. PackageJson.update can still prune empty sections.
        let create = fresh && cmd == "uninstall" && location.is_empty();
        let needs_write = create || root != pkg.content;
        update_manifest(&mut pkg, root)?;
        let file = dir.join("package.json");
        let text = pkg.render()?;
        if needs_write || fs::read_to_string(&file).is_ok_and(|old| old.trim() != text.trim()) {
            edits.push((file, text));
        }
    }
    // As in build-ideal-tree.js, a project-wide update starts from the
    // project declarations. A named update considers the current graph,
    // including constraints from consumers that were not explicitly named.
    let registry_update = cmd == "update"
        && members.is_empty()
        && selection.workspace_prefix.is_none()
        && project_manifest.get("workspaces").is_none()
        && lock.as_ref().is_some_and(|tree| {
            tree.inventory.iter().all(|(_, node)| {
                node.target.is_none()
                    && node.package["inBundle"] != true
                    && node.edges_out.values().all(|edge| {
                        modpkg_npm_package_arg::resolve(
                            Some(&edge.name),
                            &edge.spec,
                            Path::new("."),
                        )
                        .is_ok_and(|request| request.registry == Some(true))
                    })
            })
        });
    arb = arb.with_named_update(registry_update && !specs.is_empty());
    drop(preparing);
    let old_patches = project_manifest.get("patchedDependencies").cloned();
    let bundle_root = project_manifest.clone();
    for name in &deferred {
        // Preserve the declaration in both project files. The first install
        // cannot extract this package, so only defer it in the working graph.
        project_manifest["dependencies"]
            .as_object_mut()
            .and_then(|deps| deps.shift_remove(name))
            .ok_or("EINVALIDLOCK: project dependencies changed during repair")?;
        if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
            eprintln!("mod warn reify {}", Arborist::DAMAGED_LOCK_WARNING);
        }
    }
    // Arborist validates local tarball paths before invoking the fetch
    // callback. Apply the root policy first, including for a missing file.
    if cfg.get("allow-file") == Some("none") {
        let owner =
            modpkg_arborist::Node::new("", project_manifest.clone()).map_err(|e| e.to_string())?;
        let legacy = cfg.get("legacy-peer-deps") == Some("true");
        if owner.edges_out.values().any(|edge| {
            !(edge.optional() || legacy && edge.peer())
                && (edge.spec.starts_with("file:") || edge.spec.starts_with("./"))
                && modpkg_pacote::file::archive_suffix(&edge.spec)
        }) {
            return Err(super::ci::blocked_file(&cfg).to_string());
        }
    }
    let mut ideal = arb
        .build_ideal_tree_with_bundles(
            project_manifest,
            // npm rebuilds the entire graph on an unfiltered update-all,
            // refreshing transitive packages as well as direct requests.
            if (project_update || registry_update) && specs.is_empty() {
                None
            } else {
                lock.as_ref()
            },
            &updates,
            |edge| {
                if let Some(pkg) = selected.remove(&(edge.from.clone(), edge.name.clone())) {
                    return Ok(pkg);
                }
                if edge.spec.starts_with("file:") || edge.spec.starts_with("./") {
                    if cfg.get("allow-file") == Some("none")
                        || (!edge.from.is_empty()
                            && cfg.get("allow-file").unwrap_or("all") != "all")
                    {
                        return Err(super::ci::blocked_file(&cfg));
                    }
                    return modpkg_pacote::file::dependency_manifest(
                        Path::new("."),
                        &edge.spec,
                        Some(&edge.name),
                    )
                    .map_err(Error::archive_manifest);
                }
                if let Ok(spec) =
                    modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.spec, Path::new("."))
                    && spec.kind == Kind::Git
                {
                    if !edge.from.is_empty()
                        || !matches!(cfg.get("allow-git"), Some("root" | "all"))
                    {
                        return Err(blocked_source(&spec, cfg.get("allow-git") == Some("root")));
                    }
                    return modpkg_pacote::git::manifest(&cfg, &spec)
                        .map_err(|e| Error::new("EGITCHECKOUT", e));
                }
                if let Ok(spec) =
                    modpkg_npm_package_arg::resolve(Some(&edge.name), &edge.spec, Path::new("."))
                    && spec.kind == Kind::Remote
                {
                    if !edge.from.is_empty()
                        || !matches!(cfg.get("allow-remote"), Some("root" | "all"))
                    {
                        return Err(blocked_source(
                            &spec,
                            cfg.get("allow-remote") == Some("root"),
                        ));
                    }
                    return modpkg_pacote::remote::manifest(&cfg, &spec)
                        .map_err(Error::archive_manifest);
                }
                modpkg_pacote::registry::manifest(&cfg, &edge.name, &edge.spec)
                    .map_err(|e| Error::new("EFETCH", e))
            },
            |node, dest| super::ci::extract_node(&cfg, &bundle_root, node, dest),
        )
        .map_err(|e| e.to_string())?;
    drop(loading);
    // npm/cli build-ideal-tree.js checks ordinary engines after buildDeps.
    // devEngines is still enforced before any root lifecycle runs.
    if bundle_root.get("devEngines").is_none() {
        super::run_script::engines::check(&bundle_root, &cfg, true, false)?;
    }
    if warn {
        super::ci::warn_peer_overrides(&ideal);
        for warning in ideal.workspace_extension_warnings(&arb.path) {
            eprintln!("mod warn {warning}");
        }
    }
    let dry = cfg.get("dry-run") == Some("true");
    // npm/cli install.js and update.js preflight the ideal tree before
    // reify, including previews that never enter the physical installer.
    if (lock_only || dry)
        && matches!(cmd, "install" | "update")
        && cfg.get("strict-allow-scripts") == Some("true")
        && cfg.get("ignore-scripts") != Some("true")
    {
        let reviewer = super::ci::script_arborist_with_history(&cfg, script_command, history)?
            .with_install_strategy(super::ci::strategy(&cfg)?);
        ideal
            .preflight_scripts(&reviewer, super::ci::options(&cfg, false))
            .map_err(|e| e.to_string())?;
    }
    if dry {
        reify(&cfg, Some(ideal))?;
        finish_owner_hooks(report)?;
        return Ok(cfg);
    }
    let inert = if lock_only {
        // Lock-only edits do not otherwise enter reify. Apply npm's engine,
        // platform and omit rules before writing either project file.
        ideal
            .inert(super::ci::options(&cfg, false))
            .map_err(|err| err.to_string())?
    } else {
        Default::default()
    };
    // Dry runs use reify_selected above. A lock-only publication also
    // reports unreviewed scripts, despite never rebuilding dependencies.
    if lock_only
        && cfg.get("ignore-scripts") != Some("true")
        && (warn || cfg.get("json") == Some("true"))
    {
        let reviewer = super::ci::script_arborist_with_history(&cfg, script_command, history)?
            .with_install_strategy(super::ci::strategy(&cfg)?);
        ideal.unreviewed_scripts = reviewer
            .preview_script_details(&ideal, super::ci::options(&cfg, false), true)
            .map_err(|e| e.to_string())?;
    }
    // npm/cli 7acc3775 update-workspaces.js passes the initialized
    // workspace names as updates even when manifest saving is disabled.
    let updating = matches!(cmd, "update" | "init");
    let save_ideal = Arborist::should_save_ideal_tree(persist, updating);
    if !use_lock || !save_ideal {
        ideal.retain_unsaved_header(reference.as_ref());
    }
    if !save_ideal {
        if lock_only {
            report = lock_only_install_report(&cfg, &ideal, started)?;
            let options = super::ci::options(&cfg, false);
            arb.save_checked_lock_only(&ideal, options, &inert, || Ok(()))
                .map_err(|e| e.to_string())?;
        } else {
            reify(&cfg, Some(ideal))?;
        }
        finish_owner_hooks(report)?;
        return Ok(cfg);
    }
    if save_update {
        // Updating selected workspaces limits resolution. Shared hoisted
        // providers can still have top-level consumers outside the filter.
        for dir in std::iter::once(&project).chain(members.values()) {
            let dir = dir.canonicalize().map_err(|e| e.to_string())?;
            let location = dir
                .strip_prefix(&project)
                .map_err(|_| "EWORKSPACES: outside project")?
                .to_str()
                .ok_or("Invalid workspace path")?
                .replace('\\', "/");
            if update_targets.iter().any(|(loc, _)| loc == &location) {
                continue;
            }
            let pkg = modpkg_package_json::PackageJson::load(&dir)?;
            update_targets.push((location, pkg));
        }
    }
    let providers = if save_update {
        let named = (!specs.is_empty()).then_some(updates.as_slice());
        updated_providers(&ideal, named)
    } else {
        Default::default()
    };
    for (location, mut pkg) in update_targets {
        if save_updates(
            &mut ideal,
            &location,
            &mut pkg,
            &providers,
            save_prefix,
            requested,
        )? {
            ideal
                .stage_workspace_ranges(&project, &location, &pkg.content)
                .map_err(|e| e.to_string())?;
            edits.push((pkg.filename.clone(), pkg.render()?));
        }
    }
    if cmd == "uninstall"
        && let Some(root) = ideal.root()
        && root.package.get("patchedDependencies") != old_patches.as_ref()
    {
        let mut pkg = modpkg_package_json::PackageJson::load(&project)?;
        update_manifest(&mut pkg, bundle_root.clone())?;
        if let Some(patched) = root.package.get("patchedDependencies") {
            pkg.content["patchedDependencies"] = patched.clone();
        } else if let Some(fields) = pkg.content.as_object_mut() {
            fields.shift_remove("patchedDependencies");
        }
        let path = project.join("package.json");
        edits.retain(|(file, _)| file != &path);
        edits.push((path, pkg.render()?));
    }
    // Prepare and publish the public project files in separate intervals.
    // A failed reify discards the staged files and still reports preparation.
    let mut saving = (use_lock || !edits.is_empty()).then(modpkg_arborist::timing::Batch::save);
    let preparation = saving.as_mut().map(|batch| batch.interval());
    // Keep the ideal graph intact for reify and patch recovery. Lock-only
    // and linked installs do not prune omitted links from the public graph.
    let omissions = if use_lock {
        let apply_omit = !lock_only && cfg.get("install-strategy") != Some("linked");
        ideal
            .versionless_lock_omissions(super::ci::options(&cfg, false), apply_omit)
            .map_err(|e| e.to_string())?
    } else {
        Default::default()
    };
    let stage_lock = |mut resolved: Value| {
        if !omissions.is_empty()
            && let Some(packages) = resolved.get_mut("packages").and_then(Value::as_object_mut)
        {
            packages.retain(|loc, _| !omissions.contains(loc));
        }
        // meta_from_node normalizes ordinary dependency metadata. Restore
        // only the explicit additions from add-rm-pkg-deps.js after that
        // normalization, including when patch recovery restages the lock.
        for (location, name, spec) in &lock_copies {
            if let Some(owner) = resolved
                .get_mut("packages")
                .and_then(|packages| packages.get_mut(location))
                && owner["optionalDependencies"].get(name).is_some()
            {
                owner["dependencies"][name] = spec.clone().into();
            }
        }
        for name in &deferred {
            resolved["packages"][""]["dependencies"][name] =
                bundle_root["dependencies"][name].clone();
        }
        let explicit_format = cfg.get("format-package-lock") == Some("true")
            && cfg.source("format-package-lock") != Some(modpkg_config::Source::Default);
        let serialized = if cfg.get("format-package-lock") == Some("false") {
            let text = modpkg_arborist::Shrinkwrap::render_compact(&resolved)
                .map_err(|e| e.to_string())?;
            (previous.as_deref() != Some(text.as_bytes())).then_some(text)
        } else if let Some(source) = &reference
            && !explicit_format
        {
            source
                .render_if_changed(resolved)
                .map_err(|e| e.to_string())?
        } else {
            let template = if fresh {
                b"{}".as_slice()
            } else {
                &fs::read("package.json").map_err(|e| e.to_string())?
            };
            let text = if explicit_format {
                let bytes = previous.as_deref().unwrap_or_default();
                modpkg_arborist::Shrinkwrap::render_formatted(&resolved, template, bytes)
            } else {
                modpkg_arborist::Shrinkwrap::render(&resolved, template)
            }
            .map_err(|e| e.to_string())?;
            (previous.as_deref() != Some(text.as_bytes())).then_some(text)
        };
        serialized
            .map(|text| stage("package-lock.json", &text))
            .transpose()
    };

    let mut warning = None;
    let mut lock_file = if !use_lock {
        None
    } else {
        let resolved = arb
            .lockfile_for_install(
                &ideal,
                lock_version,
                cfg.get("omit-lockfile-registry-resolved") == Some("true"),
            )
            .map_err(|e| e.to_string())?;
        warning = ideal.patch_upgrade_warning(&resolved);
        stage_lock(resolved)?
    };
    // Only refresh an existing, valid Yarn v1 companion to a changed npm lock.
    // Never convert a Berry lock, overwrite a malformed document, or follow links.
    let yarn_path = project.join("yarn.lock");
    let mut yarn_edit = None;
    if lock_file.is_some()
        && persist
        && members.is_empty()
        && yarn_path.symlink_metadata().is_ok_and(|m| m.is_file())
        && let Ok(original) = fs::read_to_string(&yarn_path)
        && original.lines().any(|line| line == "# yarn lockfile v1")
        && let Ok(existing) = modpkg_arborist::yarn_lock::YarnLock::parse(&original)
        && !existing.is_empty()
    {
        let yarn = modpkg_arborist::yarn_lock::YarnLock::from_tree_at(&ideal, &project);
        if yarn.shares_selector(&existing) {
            let rendered = yarn.to_string();
            if rendered != original {
                yarn_edit = Some((original, stage("yarn.lock", &rendered)?));
            }
        }
    }
    let mut staged = Vec::new();
    for (path, text) in edits {
        let file = stage(path.to_str().ok_or("Invalid package path")?, &text)?;
        staged.push((path, file));
    }
    drop(preparation);
    let hidden = if !lock_only {
        if let Some(corrected) = reify(&cfg, Some(ideal))?
            && use_lock
        {
            if !corrected["packages"]
                .as_object()
                .is_some_and(|packages| packages.values().any(|v| v["patched"].is_object()))
            {
                warning = None;
            }
            let _restage = saving.as_mut().map(|batch| batch.interval());
            lock_file = stage_lock(corrected)?;
            // Patch recovery replaced the staged tree.
            yarn_edit = None;
        }
        None
    } else {
        report = lock_only_install_report(&cfg, &ideal, started)?;
        Some(ideal)
    };
    super::patch::warn_lock_upgrade(&cfg, warning);
    let _publication = saving
        .as_mut()
        .filter(|_| !staged.is_empty() || lock_file.is_some())
        .map(|batch| batch.interval());
    let publish = || -> Result<(), String> {
        for (path, file) in staged {
            file.persist(path).map_err(|e| e.to_string())?;
        }
        if let Some(f) = lock_file {
            f.persist("package-lock.json").map_err(|e| e.to_string())?;
            if let Some((original, file)) = yarn_edit
                && yarn_path.symlink_metadata().is_ok_and(|m| m.is_file())
                && fs::read_to_string(&yarn_path).is_ok_and(|text| text == original)
            {
                file.persist(&yarn_path).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    };
    if let Some(ideal) = hidden {
        let options = super::ci::options(&cfg, false);
        arb.save_checked_lock_only(&ideal, options, &inert, || {
            publish().map_err(|e| Error::new("EIO", e))
        })
        .map_err(|e| e.to_string())?;
    } else {
        publish()?;
    }
    finish_owner_hooks(report)?;
    Ok(cfg)
}

// npm/cli lib/commands/update.js (RFC 19).
pub(super) fn warn_update_depth(cmd: &str, cfg: &modpkg_config::Config) {
    if cmd == "update"
        && cfg.get("depth").is_some_and(|raw| {
            super::config::infinite_number(raw).is_some()
                || modpkg_config::typed_field::number(raw)
                    .and_then(|n| n.as_f64())
                    .is_some_and(|n| n != 0.0)
        })
        && !matches!(cfg.get("loglevel"), Some("silent" | "error"))
    {
        use std::io::IsTerminal;
        let color = cfg.color_for_tty(std::io::stderr().is_terminal());
        let prefix = modpkg_cli::display::log_prefix("mod", "warn", "update", color);
        eprintln!("{prefix} The --depth option no longer has any effect. See RFC0019.");
        let base = "https://github.com/npm/rfcs/blob/latest/implemented";
        eprintln!("{prefix} {base}/0019-remove-update-depth-option.md");
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_save_flags_flatten_after_project_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join(".npmrc"), "save-exact=true\n").unwrap();
        for (args, expected) in [
            (vec!["--save-prefix=~"], ""),
            (vec!["--save-exact=false"], ""),
            (vec!["--save-prefix=~", "--save-exact=false"], "~"),
            (vec!["--save-prefix=~", "--save-exact=true"], ""),
        ] {
            let flags: Vec<_> = args.into_iter().map(String::from).collect();
            let cfg = config_at(&flags, root).unwrap();
            assert_eq!(cfg.flat_save_prefix(), expected, "{flags:?}");
        }
    }

    #[test]
    fn bare_install_validates_its_loaded_root_without_a_second_read() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let file = dir.join("package.json");
        let root = json!({"name": "demo", "description": "x".repeat(1024 * 1024)});
        fs::write(&file, root.to_string()).unwrap();
        let loaded = modpkg_package_json::PackageJson::load(dir).unwrap();
        assert_eq!(loaded.content, root);

        // Poison a redundant load. An explicit edit or workspace target
        // must still open the file and report its parse error.
        fs::write(&file, "{").unwrap();
        let snapshot = Some(&loaded.content);
        assert!(edit_target(dir, "", false, snapshot).unwrap().is_none());
        for (location, source) in [("", None), ("packages/app", snapshot)] {
            let err = edit_target(dir, location, false, source).unwrap_err();
            assert!(err.starts_with("EJSONPARSE:"), "{err}");
        }
        for section in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ] {
            let invalid = json!({(section): []});
            let err = edit_target(dir, "", false, Some(&invalid)).unwrap_err();
            assert_eq!(err, format!("EINVALIDPACKAGEDATA: {section}"));
        }

        fs::write(&file, r#"{"name":"edited"}"#).unwrap();
        let pkg = edit_target(dir, "", false, None).unwrap().unwrap();
        assert_eq!(pkg.content["name"], "edited");
        let member = edit_target(dir, "packages/app", false, snapshot)
            .unwrap()
            .unwrap();
        assert_eq!(member.content["name"], "edited");
        let new = edit_target(dir, "", true, None).unwrap().unwrap();
        assert_eq!(new.content, json!({}));
    }
}
