//! Resolve the local prefix for the prefix and root commands.
mod global_prefix;
use std::path::PathBuf;
pub fn local_prefix() -> Result<PathBuf, String> {
    if let Some(prefix) = crate::utils::cmd_list::missing_project_prefix() {
        return Ok(prefix.to_owned());
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    // normalize() has already applied --prefix. A missing manifest under
    // that exact directory must not redirect edits to an ancestor project.
    if crate::utils::cmd_list::invocation_directory().is_some() {
        return Ok(cwd);
    }
    modpkg_config::Config::local_prefix(&cwd, None).map_err(|e| e.to_string())
}

/// npm renders absolute node paths using native separators. Keep
/// inventory keys, edge locations and lockfile entries slash-separated.
pub(super) fn node_path(root: &std::path::Path, location: &str) -> PathBuf {
    if location.is_empty() {
        return root.to_path_buf();
    }
    #[cfg(windows)]
    let location = location.replace('/', "\\");
    root.join(location)
}

/// Inspection commands can inherit global mode after an explicit local
/// prefix has already changed the process directory during CLI parsing.
pub(super) fn inspection_prefix(
    config: &modpkg_config::Config,
    explicit: Option<&str>,
) -> Result<PathBuf, String> {
    let path = if let Some(path) = explicit {
        path
    } else if crate::utils::cmd_list::invocation_directory().is_some() {
        return std::env::current_dir().map_err(|e| e.to_string());
    } else {
        config.get("prefix").ok_or("Missing global prefix")?
    };
    // npm resolves --prefix before asking Arborist to realpath the root.
    // A cancelled component must not trigger lstat or imply a Link root.
    modpkg_npm_package_arg::node_resolve(std::path::Path::new(path)).map_err(|e| e.to_string())
}

// Arborist realpath walks from the filesystem root and reports the first
// inaccessible component. Only reconstruct that path after a failed read. A
// missing file inside an existing tree keeps its own error.
fn failed_component(root: &std::path::Path, kind: std::io::ErrorKind) -> Option<PathBuf> {
    let mut missing = None;
    for path in root.ancestors() {
        match path.symlink_metadata() {
            Err(error) if error.kind() == kind => {
                missing = path.file_name();
            }
            // Windows lstat keeps the supplied short directory names.
            // canonicalize would expand RUNNER~1 in the diagnostic.
            Ok(_) if cfg!(windows) => return Some(path.join(missing?)),
            Ok(_) => return Some(path.canonicalize().ok()?.join(missing?)),
            Err(_) => return None,
        }
    }
    None
}

pub(super) fn missing_lstat(root: &std::path::Path) -> String {
    let path = failed_component(root, std::io::ErrorKind::NotFound);
    let raw = path.as_deref().unwrap_or(root).to_string_lossy();
    let path = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    format!("ENOENT: no such file or directory, lstat '{path}'")
}

fn failed_lstat(root: &std::path::Path, code: &'static str) -> Option<modpkg_arborist::Error> {
    let (kind, description) = match code {
        "ENOENT" => (std::io::ErrorKind::NotFound, "no such file or directory"),
        "ENOTDIR" => (std::io::ErrorKind::NotADirectory, "not a directory"),
        _ => return None,
    };
    let path = failed_component(root, kind)?;
    let raw = path.to_string_lossy();
    let path = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let message = format!("{description}, lstat '{path}'");
    Some(modpkg_arborist::Error::new(code, message))
}

pub(crate) fn rebuild_prefix_error(root: &std::path::Path, error: std::io::Error) -> String {
    let code = match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::NotADirectory => "ENOTDIR",
        _ => return error.to_string(),
    };
    failed_lstat(root, code).map_or_else(|| error.to_string(), |e| e.to_string())
}

pub(super) fn inspection_tree(
    arborist: &modpkg_arborist::Arborist,
) -> Result<modpkg_arborist::Tree, modpkg_arborist::Error> {
    arborist
        .load_global_actual(|_| true)
        .map_err(|error| failed_lstat(&arborist.path, error.code).unwrap_or(error))
}

pub fn workspace_parent(prefix: &std::path::Path) -> Result<Option<(String, PathBuf)>, String> {
    // A normalized --prefix explicitly opts out of workspace discovery.
    if crate::utils::cmd_list::invocation_directory().is_some() {
        return Ok(None);
    }
    modpkg_config::Config::workspace_parent(prefix, None).map_err(|e| e.to_string())
}

/// Resolve npm's global package store without creating it.
pub fn display(args: &[String], modules: bool) -> Result<(), String> {
    let command = if modules { "root" } else { "prefix" };
    let unknown = crate::utils::cmd_list::cli_unknowns(command, args);
    let mut cli = std::collections::BTreeMap::new();
    let mut it = args.iter().peekable();
    let mut options = super::ls::InspectionOptions::default();
    while let Some(arg) = it.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if key != "--global" && options.dependency(arg, &mut it, &mut cli, |_| {})? {
            continue;
        }
        let switch = match key {
            "-g" | "--global" => Some(("global", true)),
            "--no-global" | "--local" => Some(("global", false)),
            "-f" | "--force" => Some(("force", true)),
            "--no-force" => Some(("force", false)),
            "-l" => Some(("long", true)),
            "-p" => Some(("parseable", true)),
            "--strict-npmrc" => Some(("strict-npmrc", true)),
            "--no-strict-npmrc" => Some(("strict-npmrc", false)),
            "--color" => Some(("color", true)),
            "--no-color" => Some(("color", false)),
            "--include-workspace-root" => Some(("include-workspace-root", true)),
            "--no-include-workspace-root" => Some(("include-workspace-root", false)),
            "--json" => Some(("json", true)),
            "--no-json" => Some(("json", false)),
            "--workspaces" => Some(("workspaces", true)),
            "--no-workspaces" => Some(("workspaces", false)),
            _ => key.strip_prefix("--").and_then(|name| {
                let (name, negated) = modpkg_cli::npx::npm_negation(name);
                matches!(
                    name,
                    "long" | "parseable" | "unicode" | "progress" | "update-notifier"
                )
                .then_some((name, !negated))
            }),
        };
        if let Some((name, positive)) = switch {
            let color = key == "--color";
            let workspaces = name == "workspaces";
            let operand = inline.or_else(|| {
                it.next_if(|next| {
                    matches!(next.as_str(), "true" | "false")
                        || (color && *next == "always")
                        || (workspaces && *next == "null")
                })
                .map(String::as_str)
            });
            if let Some(literal) =
                operand.filter(|v| (color && *v == "always") || (workspaces && *v == "null"))
            {
                cli.insert(name.to_owned(), literal.into());
                continue;
            }
            let value = match operand {
                None | Some("true") => positive,
                Some("false") => !positive,
                // nopt leaves other values as unused path command positionals.
                Some(_) if workspaces => positive,
                _ => return Err(format!("EUSAGE: invalid boolean for {key}")),
            };
            cli.insert(name.to_owned(), value.to_string());
            continue;
        }
        if super::ls::listing_option(arg, &mut it, &mut cli, |_| {})? {
            continue;
        }
        let (key, value) = match arg.as_str() {
            "--" => break,
            "-s" | "--silent" => ("loglevel", "silent"),
            "-q" | "--quiet" => ("loglevel", "warn"),
            "--loglevel" => ("loglevel", it.next().ok_or("Missing loglevel")?.as_str()),
            s if s.starts_with("--loglevel=") => ("loglevel", &s[11..]),
            "--workspace" | "-w" => (
                "workspace",
                it.next_if(|s| *s != "--").map_or("true", String::as_str),
            ),
            s if s.starts_with("--workspace=") => ("workspace", &s[12..]),
            s if s.starts_with("-w=") => ("workspace", &s[3..]),
            "--prefix" => ("prefix", it.next().ok_or("Missing prefix")?.as_str()),
            s if s.starts_with("--prefix=") => ("prefix", &s[9..]),
            s if s.starts_with("--cache=") => ("cache", &s[8..]),
            s if s.starts_with("--registry=") => ("registry", &s[11..]),
            s if s.starts_with("--userconfig=") => ("userconfig", &s[13..]),
            s if s.starts_with("--globalconfig=") => ("globalconfig", &s[15..]),
            // Neither command consumes positionals. Defer unknown flags
            // until workspace selection and config loading are complete.
            s if !s.starts_with('-') || !unknown.is_empty() => continue,
            _ => return Err("EUSAGE: mod prefix | root [--global] [--prefix path]".into()),
        };
        cli.insert(key.to_owned(), value.to_owned());
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let (cfg, global_prefix) = global_prefix::load(&cwd, std::env::vars_os(), &cli)?;
    if !matches!(cfg.get("loglevel"), Some("silent" | "error")) {
        options.report_invalid(&cfg);
        super::script_env::report_legacy(&cfg, args);
    }
    crate::base_cmd::warn_force(&cfg);
    let global = cfg.get("global") == Some("true") || cfg.get("location") == Some("global");
    if cfg.get("workspaces") == Some("false") && !cfg.get_all("workspace").is_empty() {
        return Err("Cannot use --no-workspaces and --workspace at the same time".into());
    }
    // npm ignores an implicitly discovered workspace for these commands.
    // An explicit selector at the root still goes through npm.execCommandClass.
    if (cfg.get("workspaces") == Some("true") || !cfg.get_all("workspace").is_empty())
        && cfg
            .get_all_at(modpkg_config::Source::Default, "workspace")
            .is_empty()
    {
        if global {
            return Err("Workspaces not supported for global packages".into());
        }
        return Err("ENOWORKSPACES: This command does not support workspaces.".into());
    }
    crate::base_cmd::validate_cli(&cfg, &unknown, |warning| eprintln!("mod warn {warning}"))?;
    super::run_script::engines::check_project_developer(&cfg)?;
    let prefix = if global {
        global_prefix.as_path()
    } else {
        cfg.prefix().ok_or("Missing prefix")?
    };
    let paths = modpkg_cli::npm::Paths::new(&cwd, prefix, global, cfg!(windows));
    let path = if modules { paths.dir } else { paths.prefix };
    println!("{}", path.display());
    Ok(())
}
