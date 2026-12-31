//! npm/cli lib/commands/init.js. Registry downloads require an explicit --yes.
use modpkg_config::{Config, typed_field::js_space};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Component, Path, PathBuf},
};

fn ask(label: &str, current: &str) -> Result<String, String> {
    // promzard adds a colon to field names; init's final question is
    // passed straight to read, which supplies just the trailing space.
    let suffix = if label.ends_with('?') { "" } else { ":" };
    print!("{label}{suffix} ");
    if !current.is_empty() {
        print!("({}) ", current.replace(char::is_control, ""))
    }
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Err("Canceled".into());
    }
    // read preserves the answer, including leading and trailing spaces.
    Ok(line.trim_end_matches(['\r', '\n']).into())
}

fn template(dir: &Path, cfg: &Config, yes: bool) -> Result<bool, String> {
    if !yes {
        println!("This utility will walk you through creating a package.json file.
It only covers the most common items, and tries to guess sensible defaults.

See `mod help init` for definitive documentation on these fields and exactly what they do.

Use `mod install <pkg>` afterwards to install a package and save it as a dependency in the package.json file.

Press ^C at any time to quit.");
    }
    let pkg = modpkg_init_package_json::prepare_with_feedback(dir, cfg, !yes, ask, |message| {
        println!("{}", crate::utils::error_message::terminal(message));
    })?;
    // init-package-json checks the literal silent setting. The --silent
    // shorthand changes loglevel, which only affects npm diagnostics.
    let silent = cfg.get("silent") == Some("true");
    Ok(modpkg_init_package_json::finish(pkg, yes, silent, ask, io::stdout())?.is_some())
}

fn initializer_args(dir: &Path, args: &[String]) -> Result<Vec<String>, String> {
    let mut args = args.to_vec();
    let name = &args[0];
    let unsupported = || {
        format!(
            "EUNSUPPORTED: Unrecognized initializer: {name}\n\
             For more package binary executing power check out `npx`:\n\
             https://docs.npmjs.com/cli/commands/npx"
        )
    };
    // init.js matches /^@[^/]+$/ and destructures the first two
    // fields following the leading @. A lone @ still goes through npa.
    let package = if name.starts_with('@') && name.len() > 1 && !name.contains('/') {
        let mut parts = name[1..].split('@');
        let scope = parts.next().unwrap();
        let version = parts.next().unwrap_or_default();
        let base = format!("@{scope}/create");
        if version.is_empty() {
            base
        } else {
            format!("{base}@{version}")
        }
    } else {
        let spec =
            modpkg_npm_package_arg::npa(name, dir).map_err(super::install::argument_error)?;
        if spec.hosted.is_some() {
            // req.hosted describes the source, excluding a package alias.
            // Rewrite only the repository coordinates in the full request.
            let source = &spec.raw_spec;
            let host = modpkg_hosted_git_info::from_url(source).ok_or_else(unsupported)?;
            let user = host.user.ok_or_else(unsupported)?;
            let project = format!("{user}/{}", host.project);
            if !name.contains(&project) {
                return Err(unsupported());
            }
            name.replacen(&project, &format!("{user}/create-{}", host.project), 1)
        } else {
            if spec.registry != Some(true) {
                return Err(unsupported());
            }
            // execCreate calls req.name.replace for registry requests.
            // A nameless range fails here without an npm error code.
            let name = spec
                .name
                .ok_or("Cannot read properties of undefined (reading 'replace')")?;
            let pkg = if let Some((scope, name)) = name.split_once('/') {
                format!("{scope}/create-{name}")
            } else {
                format!("create-{name}")
            };
            format!("{pkg}@{}", spec.raw_spec)
        }
    };
    args[0] = package;
    Ok(args)
}

fn create(
    root: &Path,
    dir: &Path,
    cfg: &Config,
    args: &[String],
    workspace: bool,
    notice: &mut dyn FnMut(&str),
) -> Result<bool, String> {
    let args = initializer_args(dir, args)?;
    // libnpmexec resolves the translated root request before checking
    // installation consent. Never fetch an initializer rejected by policy.
    let spec =
        modpkg_npm_package_arg::npa(&args[0], dir).map_err(super::install::argument_error)?;
    super::install::check_root_source(cfg, &spec)?;
    let mut opts = modpkg_run_script::RunOptions::new(dir, "npx");
    opts.env = super::script_env::script_env_for_selection(cfg, root, "init", workspace);
    opts.script_shell = cfg.script_shell().map(Into::into);
    // Keep the logical bin selected by libnpmexec, not the local shim path.
    let mut command = String::new();
    let mut banner = |line: &str| {
        notice(line);
        command = super::exec::notice_script(line).to_owned();
    };
    let context = modpkg_libnpmexec::ExecContext {
        notice: Some(&mut banner),
        missing_shell: if cfg.source("script-shell") == Some(modpkg_config::Source::Cli)
            && !cfg.interpolated("script-shell")
            && opts.script_shell.is_some()
        {
            Some(crate::utils::error_message::missing_shell)
        } else {
            None
        },
        ..Default::default()
    };
    // The project cannot opt into downloads on the user's behalf.
    let yes = match (cfg.source("yes"), cfg.get("yes")) {
        (Some(modpkg_config::Source::Cli), Some("true")) => Some(true),
        (_, Some("false")) => Some(false),
        _ => None,
    };
    let resolve_tags = cfg.offline() || yes == Some(true);
    let local = super::exec::local_requests(cfg, root, &args, 1, resolve_tags)?;
    let approved = super::exec::preflight_install(cfg, root, &[], &local, yes)?;
    let code = if approved && super::exec::registry_specs(root, &args[..1]) {
        super::exec::exec_registry(cfg, root, opts, &[], (None, &args), context)?
    } else if approved {
        let (dir, names) = super::exec::install(cfg, &args[..1])?;
        modpkg_libnpmexec::exec_installed_with_context(
            root,
            opts,
            dir.path(),
            &names,
            true,
            (None, &args),
            context,
        )?
    } else {
        modpkg_libnpmexec::exec_local_with_context(root, opts, &[], None, &local, None, context)?
    };
    if code != 0 {
        // init is not a shellout command. Preserve the numeric status and
        // report the same structured diagnostic as a failed owner script.
        let mut display = modpkg_run_script::RunOptions::new(dir, "npx");
        display.script_shell = cfg.script_shell().map(Into::into);
        // The POSIX notice quotes the executable. Render its arguments with
        // promise-spawn's regular quoting, keeping redacted notices opaque.
        if let Some((bin, _)) = command.strip_prefix('\'').and_then(|s| s.split_once('\''))
            && !bin.is_empty()
            && bin
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            display.cmd = Some(bin.into());
            display.args = args[1..].to_vec();
        } else {
            display.cmd = Some(command);
        }
        let detail = super::run_script::owner_diagnostic(&display, &serde_json::Value::Null);
        let path = dir.to_string_lossy().replace(char::is_control, "");
        return Err(format!(
            "ELIFECYCLE: command failed\ncode {code}\ncommand {detail}\npath {path}"
        ));
    }
    Ok(true)
}

fn workspace_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    // Resolve like init.js wPath, but keep every step inside this project.
    // Check each component before allowing a later ".." to cancel it.
    let input = Path::new(raw);
    let relative = if input.is_absolute() {
        input
            .strip_prefix(root)
            .map_err(|_| "Invalid workspace directory")?
    } else {
        input
    };
    let mut path = root.to_owned();
    for part in relative.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir if path != root => {
                path.pop();
            }
            Component::Normal(name) if name != ".git" && name != "node_modules" => path.push(name),
            _ => return Err("Invalid workspace directory".into()),
        }
        if path.is_symlink() {
            return Err("Symlinked workspace path".into());
        }
    }
    if path == root {
        return Err("Expected a workspace directory below the project root".into());
    }
    Ok(path)
}

pub fn init(
    args: &[String],
    exit: &mut crate::utils::exit_handler::ExitHandler,
) -> Result<(), String> {
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let mut values = BTreeMap::new();
    let mut workspaces = vec![];
    let mut cli_order = Vec::new();
    let mut negated_types = Vec::new();
    let mut save_flag = None;
    let mut typed = super::script_env::TypedOptions::default();

    let mut initializer = vec![];
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        // Leading -m and long version options can precede the initializer.
        // Preserve the arguments after -- even when a value was omitted.
        let next = iter.peek().map(|arg| arg.as_str());
        let version = crate::utils::cmd_list::version_value(flag, value, next);
        if let Some((name, raw, width)) = version {
            values.insert(name[2..].into(), raw.to_owned());
            if width == 2 {
                let _ = iter.next();
            }
            continue;
        }
        let key = match flag {
            "-y" | "--no" | "-n" => "yes",
            "-f" => "force",
            "-g" | "--local" => "global",
            "-l" => "long",
            "-p" => "parseable",
            "-S" => "save",
            "-E" => "save-exact",
            "-B" => "save-bundle",
            "-D" => "save-dev",
            "-P" => "save-prod",
            "-O" => "save-optional",
            _ => flag
                .strip_prefix("--no-")
                .or_else(|| flag.strip_prefix("--"))
                .unwrap_or_default(),
        };
        if !key.is_empty() && !cli_order.iter().any(|name| name == key) {
            cli_order.push(key.to_owned());
        }
        // nopt passes booleans to URL and Semver validators for --no-*.
        // The last value wins, including a later valid positive option.
        if matches!(
            key,
            "init-version" | "init.version" | "init-author-url" | "init.author.url"
        ) {
            negated_types.retain(|name| *name != key);
            if flag.starts_with("--no-") {
                let operand = value.or_else(|| {
                    iter.next_if(|arg| matches!(arg.as_str(), "true" | "false"))
                        .map(String::as_str)
                });
                let raw = match operand {
                    Some("false") => "true",
                    _ => "false",
                };
                typed.record(key, Some(raw));
                negated_types.push(key);
                continue;
            }
        }
        if matches!(
            key,
            "yes"
                | "allow-same-version"
                | "commit-hooks"
                | "git-tag-version"
                | "sign-git-commit"
                | "sign-git-tag"
                | "force"
                | "global"
                | "production"
                | "optional"
                | "dev"
                | "dry-run"
                | "all"
                | "if-present"
                | "rebuild-bundle"
                | "legacy-bundling"
                | "global-style"
                | "legacy-peer-deps"
                | "strict-peer-deps"
                | "prefer-dedupe"
                | "engine-strict"
                | "color"
                | "json"
                | "long"
                | "parseable"
                | "progress"
                | "unicode"
                | "update-notifier"
                | "include-workspace-root"
                | "workspaces"
                | "workspaces-update"
                | "audit"
                | "fund"
                | "bin-links"
                | "install-links"
                | "save"
                | "save-exact"
                | "save-bundle"
                | "save-dev"
                | "save-prod"
                | "save-optional"
                | "save-peer"
                | "package-lock"
                | "format-package-lock"
                | "omit-lockfile-registry-resolved"
                | "package-lock-only"
                | "ignore-scripts"
                | "strict-allow-scripts"
                | "strict-npmrc"
                | "offline"
                | "prefer-offline"
                | "prefer-online"
                | "foreground-scripts"
                | "init-private"
        ) {
            super::install::checked_save_type(flag, &mut save_flag)?;
            // nopt also accepts explicit alternatives on mixed boolean types.
            let alternate = match key {
                "yes" | "production" | "optional" | "workspaces" => Some("null"),
                "color" => Some("always"),
                _ => None,
            };
            let operand = value.or_else(|| {
                iter.next_if(|next| {
                    matches!(next.as_str(), "true" | "false") || Some(next.as_str()) == alternate
                })
                .map(String::as_str)
            });
            if let Some(value) = operand.filter(|value| Some(*value) == alternate) {
                values.insert(key.into(), value.into());
                continue;
            }
            let negative = flag.starts_with("--no-") || matches!(flag, "--no" | "-n" | "--local");
            let enabled = match operand {
                None | Some("true") => !negative,
                Some("false") => negative,
                Some(_) => return Err(format!("EUSAGE: expected a boolean for {flag}")),
            };
            values.insert(key.into(), enabled.to_string());
            continue;
        }
        match flag {
            flag if crate::utils::cmd_list::install_choice(flag) => {
                let kind = value.or_else(|| iter.next_if(|next| *next != "--").map(String::as_str));
                typed.record(&flag[2..], kind);
            }
            _ if crate::utils::cmd_list::reset_install_choice(arg) => {
                typed.record(key, Some("null"));
            }
            "-s" | "--silent" => {
                values.insert("loglevel".into(), "silent".into());
            }
            "-q" | "--quiet" => {
                values.insert("loglevel".into(), "warn".into());
            }
            "-C" | "--prefix" => {
                let path = value
                    .or_else(|| iter.next().map(String::as_str))
                    .filter(|path| *path != "--")
                    .ok_or("Missing prefix")?;
                // An explicit empty path binds cwd instead of discovering an ancestor.
                let path = if path.is_empty() { "." } else { path };
                values.insert("prefix".into(), path.into());
            }
            "--userconfig"
            | "--globalconfig"
            | "--loglevel"
            | "--location"
            | "--script-shell"
            | "--node-gyp"
            | "--registry"
            | "--tag"
            | "--save-prefix"
            | "--pack-destination"
            | "--user-agent"
            | "--before"
            | "--depth"
            | "--min-release-age"
            | "--min-release-age-exclude"
            | "--os"
            | "--cpu"
            | "--libc"
            | "--cache"
            | "--allow-git"
            | "--allow-directory"
            | "--allow-file"
            | "--allow-remote"
            | "--allow-scripts"
            | "--scope"
            | "--init.author.name"
            | "--init.author.email"
            | "--init.author.url"
            | "--init.license"
            | "--init.version"
            | "--init-version"
            | "--init-author-name"
            | "--init-author-email"
            | "--init-author-url"
            | "--init-license"
            | "--init-type"
            | "-w"
            | "--workspace" => {
                // nopt gives bare scalar String options an empty value and
                // leaves the next switch for parsing. URL and Semver differ.
                let scalar = matches!(
                    flag,
                    "--scope"
                        | "--tag"
                        | "--save-prefix"
                        | "--pack-destination"
                        | "--user-agent"
                        | "--init.author.name"
                        | "--init.author.email"
                        | "--init.license"
                        | "--init-author-name"
                        | "--init-author-email"
                        | "--init-license"
                        | "--init-type"
                );
                let value = value
                    .or_else(|| {
                        // nopt's [String, Array] workspace option keeps a
                        // missing operand as "true" and releases the separator.
                        let missing = iter.peek().is_none_or(|next| *next == "--");
                        let separator = scalar && iter.peek().is_some_and(|next| *next == "--");
                        if separator || (missing && matches!(flag, "-w" | "--workspace")) {
                            Some("true")
                        } else if missing && flag == "--depth" {
                            Some("1")
                        } else if scalar
                            && iter.peek().is_none_or(|next| {
                                next.starts_with('-')
                                    && !next.starts_with("---")
                                    && !matches!(next.as_str(), "-" | "--")
                            })
                        {
                            Some("")
                        } else {
                            iter.next().map(String::as_str)
                        }
                    })
                    .ok_or("EUSAGE: missing init option value")?;
                if flag == "--script-shell" && value == "false" {
                    values.insert("script-shell".into(), "null".into());
                } else if matches!(flag, "--min-release-age-exclude" | "--allow-scripts") {
                    super::script_env::push_kind(&mut values, key, value.trim_matches(js_space));
                } else if matches!(flag, "-w" | "--workspace") {
                    workspaces.push(value.trim_matches(js_space))
                } else {
                    let key = &flag[2..];
                    if matches!(
                        key,
                        "init-version"
                            | "init.version"
                            | "init-author-url"
                            | "init.author.url"
                            | "before"
                            | "location"
                            | "depth"
                            | "min-release-age"
                    ) {
                        typed.record(key, Some(value));
                    } else {
                        values.insert(key.into(), value.into());
                    }
                }
            }
            "--" => {
                initializer.extend(iter.cloned());
                break;
            }
            s if s != "-" && s.starts_with('-') => {
                return Err("EUSAGE: unsupported init option".into());
            }
            _ => initializer.push(arg.clone()),
        }
    }
    // A new subdirectory inherits the nearest project's npmrc. The template
    // still writes to cwd, and explicit config paths are relative to cwd.
    let invalid = typed.apply(&mut values);
    // nopt validateUrl stores URL.parse(value).href. Preserve the literal
    // empty string, which is another valid init-author-url choice.
    for key in ["init-author-url", "init.author.url"] {
        if let Some(raw) = values.get_mut(key)
            && let Ok(parsed) = url::Url::parse(raw)
        {
            *raw = parsed.into();
        }
    }
    // Creators need the same owner and implicit workspace as templates.
    let cfg = Config::discover_with_cli(&cwd, &values).map_err(|e| e.to_string())?;
    super::install::validate_save_types(&cfg, save_flag)?;
    // Errors after config resolution use the same effective display
    // settings as the template and initializer, including npmrc defaults.
    exit.configure_output(&cfg);
    crate::base_cmd::validate_cli(&cfg, &[], |message| eprintln!("mod warn {message}"))?;
    super::config::report_deprecated(&cfg, &cli_order);
    crate::base_cmd::warn_force(&cfg);
    // init.js execWorkspaces uses the selected config layer's complete
    // list. A CLI filter replaces the environment or npmrc list.
    if workspaces.is_empty() && cfg.source("workspace") != Some(modpkg_config::Source::Default) {
        workspaces.extend(cfg.get_all("workspace").iter().map(String::as_str));
    }
    if !workspaces.is_empty() && cfg.get("workspaces") == Some("false") {
        return Err(super::workspaces::WORKSPACE_CONFLICT.into());
    }
    // Explicit selectors are relative to localPrefix. Config discovers an
    // implicit member as an absolute path, even in a subdirectory of it.
    let project = cfg
        .path(modpkg_config::Source::Project)
        .and_then(Path::parent)
        .unwrap_or(&cwd);
    if workspaces.is_empty()
        && cfg.get("workspaces") != Some("false")
        && cfg.source("workspace") == Some(modpkg_config::Source::Default)
        && let Some(member) = cfg.get("workspace")
    {
        let relative = Path::new(member)
            .strip_prefix(project)
            .ok()
            .and_then(Path::to_str)
            .ok_or("Invalid workspace directory")?;
        workspaces.push(relative);
    }
    let workspace_mode = !workspaces.is_empty() || cfg.get("workspaces") == Some("true");
    let global = cfg.get("global") == Some("true") || cfg.get("location") == Some("global");
    if workspace_mode && global {
        return Err("Workspaces not supported for global packages".into());
    }
    super::run_script::engines::check_developer(project, &cfg)?;
    let workspaces = workspaces
        .into_iter()
        .map(|raw| workspace_path(project, raw))
        .collect::<Result<Vec<_>, _>>()?;
    let include_root = cfg.get("include-workspace-root") == Some("true");
    let quiet = matches!(cfg.get("loglevel"), Some("silent" | "error"));
    if !quiet {
        let color = cfg.color_for_tty(io::stderr().is_terminal());
        super::script_env::report_invalid_with_switches(invalid, &negated_types, color);
    }
    let yes = cfg.get("yes") == Some("true") || cfg.get("force") == Some("true");
    let update = !workspaces.is_empty()
        && initializer.is_empty()
        && cfg.get("workspaces-update") != Some("false");
    if update
        && cfg.get("strict-allow-scripts") == Some("true")
        && cfg.get("ignore-scripts") != Some("true")
    {
        crate::utils::resolve_allow_scripts::check_project(&cfg)?;
    }
    let warn = |message: &str| {
        if !quiet {
            let color = cfg.color_for_tty(io::stderr().is_terminal());
            let prefix = modpkg_cli::display::log_prefix("mod", "warn", "init", color);
            eprintln!("{prefix} {message}");
        }
    };
    let mut banner = (!initializer.is_empty()).then(|| super::exec::npx_notices(project, &cfg));
    let initialize = |dir: &Path| {
        if let Some(notice) = banner.as_mut() {
            create(project, dir, &cfg, &initializer, workspace_mode, notice)
        } else {
            match template(dir, &cfg, yes) {
                Err(e) if e == "Canceled" => {
                    warn("canceled");
                    Ok(false)
                }
                result => result,
            }
        }
    };
    let initialized = initialize_packages(
        &cwd,
        project,
        workspaces,
        workspace_mode,
        include_root,
        warn,
        initialize,
    )?;
    if initialized && update {
        // update-workspaces always disables audit and funding for this reify,
        // even when the caller enabled them for the outer init command.
        let mut flags = vec!["--no-audit".to_owned(), "--no-fund".to_owned()];
        // npm flattens these aliases in first-seen key order, using the
        // last value of each. Preserve that order across the nested install.
        for key in &cli_order {
            if matches!(key.as_str(), "legacy-bundling" | "global-style") {
                flags.push(format!("--{key}={}", values[key]));
            }
        }
        for key in ["omit", "include", "min-release-age-exclude"] {
            if let Some(kinds) = values.get(key) {
                for kind in kinds.split("\n\n").filter(|kind| !kind.is_empty()) {
                    flags.push(format!("--{key}={kind}"));
                }
            }
        }
        for key in [
            "offline",
            "prefer-offline",
            "prefer-online",
            "foreground-scripts",
            "production",
            "optional",
            "dev",
            "only",
            "also",
            "dry-run",
            "legacy-peer-deps",
            "strict-peer-deps",
            "prefer-dedupe",
            "engine-strict",
            "allow-same-version",
            "commit-hooks",
            "git-tag-version",
            "sign-git-commit",
            "sign-git-tag",
            "preid",
            "tag-version-prefix",
            "force",
            "bin-links",
            "rebuild-bundle",
            "install-links",
            "install-strategy",
            "before",
            "depth",
            "min-release-age",
            "os",
            "cpu",
            "libc",
            "audit-level",
            "save",
            "save-exact",
            "save-bundle",
            "save-dev",
            "save-prod",
            "save-optional",
            "save-peer",
            "package-lock",
            "format-package-lock",
            "omit-lockfile-registry-resolved",
            "package-lock-only",
            "lockfile-version",
            "userconfig",
            "globalconfig",
            "loglevel",
            "color",
            "json",
            "all",
            "long",
            "parseable",
            "progress",
            "unicode",
            "update-notifier",
            "strict-allow-scripts",
            "strict-npmrc",
            "ignore-scripts",
            "registry",
            "tag",
            "save-prefix",
            "pack-destination",
            "user-agent",
            "cache",
            "allow-git",
            "allow-directory",
            "allow-file",
            "allow-remote",
            "script-shell",
            "node-gyp",
        ] {
            if let Some(value) = values.get(key) {
                // Config paths were resolved from the invocation directory.
                let value = match key {
                    "userconfig" | "globalconfig" | "cache" | "node-gyp" => {
                        cfg.get(key).unwrap_or(value)
                    }
                    _ => value,
                };
                flags.push(format!("--{key}={value}"));
            }
        }
        if project != cwd.as_path() {
            crate::utils::cmd_list::change_directory(project).map_err(|e| e.to_string())?;
        }
        // Keep init's own JSON and logging settings for the nested reify.
        super::install::install_with_config("init", &flags, None, None)?;
    }
    Ok(())
}

fn initialize_packages(
    invocation: &Path,
    project: &Path,
    workspaces: Vec<PathBuf>,
    workspace_mode: bool,
    include_root: bool,
    warn: impl Fn(&str),
    mut initialize: impl FnMut(&Path) -> Result<bool, String>,
) -> Result<bool, String> {
    if (!workspace_mode || include_root) && !initialize(invocation)? {
        return Ok(false);
    }
    if !workspace_mode {
        return Ok(false);
    }
    let load_root = || {
        if project.join("package.json").is_symlink() {
            return Err("Refusing symlinked root manifest".into());
        }
        super::pkg::load_for_normalize(project)
    };
    let mut original = load_root().inspect_err(|e| {
        if e.starts_with("ENOENT") {
            warn("Missing package.json. Try with `--include-workspace-root`.");
        }
    })?;
    // init.js normalizes the original workspace map before mkdir. Keep
    // load_root itself raw so registering members preserves unrelated fields.
    original.normalize()?;
    // With no explicit or implicit target, --workspaces validates the root
    // but never rewrites all existing members.
    if workspaces.is_empty() {
        return Ok(false);
    }
    let mut initialized = false;
    for path in workspaces {
        fs::create_dir_all(&path).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists && path.is_file() {
                return format!("EEXIST: file already exists, mkdir '{}'", path.display());
            }
            if e.kind() == io::ErrorKind::NotADirectory {
                return format!("ENOTDIR: not a directory, mkdir '{}'", path.display());
            }
            // Node's recursive mkdir retries missing parents on Windows.
            #[cfg(windows)]
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::AlreadyExists
            ) && let Some(file) = path.ancestors().skip(1).find(|p| p.is_file())
            {
                return format!("ENOTDIR: not a directory, mkdir '{}'", file.display());
            }
            e.to_string()
        })?;
        if !initialize(&path)? {
            continue;
        }
        // init.js setWorkspace validates workspace patterns after the
        // template runs. A malformed root JSON document still fails above.
        // Match every target against the original patterns. init.js only
        // sees conflicts introduced by registration during the final update.
        if original.content.get("workspaces") == Some(&serde_json::Value::Null) {
            return Err("Cannot read properties of null (reading 'packages')".into());
        }
        let existing = modpkg_map_workspaces::map_workspaces(&original.content, project, &[])
            .map_err(|e| format!("{}: {}", e.code, e))?;
        if !path.join("package.json").is_file() {
            continue;
        }
        initialized = true;
        if existing.values().any(|p| p == &path) {
            continue;
        }
        // Reload only for a registration write. A skipped initializer can
        // leave a partially written owner that this command must not read.
        let mut root = load_root()?;
        let rel = path
            .strip_prefix(project)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        // A creator may have replaced this field since the initial map.
        // setWorkspace spreads the fresh value and validates the resulting
        // list with PackageJson.update before writing any owner changes.
        use serde_json::Value;
        let mut entries = match root.content["workspaces"].take() {
            Value::Array(items) => items,
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            value if !modpkg_package_json::has_content(&value) => Vec::new(),
            _ => return Err("(pkgJson.content.workspaces || []) is not iterable".into()),
        };
        entries.push(rel.into());
        root.update(&serde_json::json!({"workspaces":entries}))?;
        root.save().map_err(|e| e.to_string())?;
    }
    Ok(initialized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_package_json::PackageJson;

    #[test]
    fn root_initialization_policy() {
        use crate::utils::resolve_allow_scripts::{Mode, policy};
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let member = workspace_path(root, "packages/a").unwrap();
        let home = root.to_string_lossy().into_owned();
        let env = BTreeMap::from([("HOME".into(), home.clone()), ("PREFIX".into(), home)]);
        let cli = BTreeMap::from([("strict-allow-scripts".into(), "true".into())]);
        let cfg = Config::load_from(root, &env, &cli, None).unwrap();
        assert!(policy(&cfg, root, Mode::Project).unwrap().is_null());
        let initialize = |path: &Path| {
            let pkg = if path == root {
                json!({"name":"project","version":"1.0.0","allowScripts":{"native":true}})
            } else {
                json!({"name":"a","version":"1.0.0"})
            };
            fs::write(path.join("package.json"), pkg.to_string()).unwrap();
            Ok(true)
        };
        let result = initialize_packages(root, root, vec![member], true, true, |_| {}, initialize);
        assert!(result.unwrap());
        assert_eq!(cfg.get("strict-allow-scripts"), Some("true"));
        // Use the same policy resolution as ci::script_arborist_for_selection at reify time.
        let selected = policy(&cfg, root, Mode::Project).unwrap();
        assert_eq!(selected, json!({"native":true}));
        let project = PackageJson::load(root).unwrap().content;
        assert_eq!(project["workspaces"], json!(["packages/a"]));
    }

    // npm/cli 7acc3775 lib/commands/init.js setWorkspace reloads the
    // manifest before appending the new workspace. Never restore stale data.
    #[test]
    fn initializer_changes_to_the_owner_are_not_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        fs::write(&file, r#"{"name":"root"}"#).unwrap();
        let member = root.join("member");
        let initialize = |path: &Path| {
            fs::write(path.join("package.json"), r#"{"name":"member"}"#).unwrap();
            let updated = r#"{"name":"root","custom":true,"workspaces":["other/*"]}"#;
            fs::write(&file, updated).unwrap();
            Ok(true)
        };
        let result = initialize_packages(root, root, vec![member], true, false, |_| {}, initialize);
        assert!(result.unwrap());
        let owner = PackageJson::load(root).unwrap().content;
        assert_eq!(owner["custom"], true);
        let workspaces = serde_json::json!(["other/*", "member"]);
        assert_eq!(owner["workspaces"], workspaces);
    }

    // npm/cli 7acc3775 init.js setWorkspace and @npmcli/package-json
    // lib/update-workspaces.js validate a creator's freshly written list.
    #[test]
    fn workspace_registration_validates_the_reloaded_list() {
        use serde_json::json;
        for (raw, expected) in [
            (json!(null), Some(json!(["member"]))),
            (json!(false), Some(json!(["member"]))),
            (json!("ab"), Some(json!(["a", "b", "member"]))),
            (json!(["keep", 1]), None),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let file = root.join("package.json");
            fs::write(&file, r#"{"name":"root"}"#).unwrap();
            let paths = vec![root.join("member")];
            let changed = json!({"name":"new","workspaces":raw}).to_string();
            let init = |path: &Path| {
                fs::write(path.join("package.json"), r#"{"name":"member"}"#).unwrap();
                fs::write(&file, &changed).unwrap();
                Ok(true)
            };
            let result = initialize_packages(root, root, paths, true, false, |_| {}, init);
            if let Some(items) = expected {
                assert!(result.unwrap());
                let pkg = PackageJson::load(root).unwrap();
                assert_eq!(pkg.content, json!({"name":"new","workspaces":items}));
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    "EWORKSPACESINVALID: workspaces should be an array of strings."
                );
                assert_eq!(fs::read_to_string(&file).unwrap(), changed);
                assert!(root.join("member/package.json").is_file());
            }
        }
    }

    #[test]
    fn initializer_parse_errors_do_not_restore_the_previous_owner() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = root.join("package.json");
        fs::write(&file, r#"{"name":"root"}"#).unwrap();
        let member = root.join("member");
        let initialize = |path: &Path| {
            fs::write(path.join("package.json"), r#"{"name":"member"}"#).unwrap();
            fs::write(&file, "{invalid").unwrap();
            Ok(true)
        };
        let result = initialize_packages(root, root, vec![member], true, false, |_| {}, initialize);
        let error = result.unwrap_err();
        assert!(error.contains("EJSONPARSE"), "{error}");
        assert_eq!(fs::read_to_string(file).unwrap(), "{invalid");
    }

    // npm/cli 7acc3775 lib/commands/init.js setWorkspace skips PackageJson.load
    // both for an existing glob match and for an absent initializer output.
    #[test]
    fn skipped_workspace_registrations_do_not_reload_the_owner() {
        for covered in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let file = root.join("package.json");
            fs::write(&file, r#"{"name":"root","workspaces":["packages/*"]}"#).unwrap();
            let paths = vec![root.join("packages/new")];
            let initialize = |path: &Path| {
                if covered {
                    fs::write(path.join("package.json"), r#"{"name":"new"}"#).unwrap();
                }
                fs::write(&file, "{invalid").unwrap();
                Ok(true)
            };
            let result = initialize_packages(root, root, paths, true, false, |_| {}, initialize);
            assert_eq!(result.unwrap(), covered);
            assert_eq!(fs::read_to_string(file).unwrap(), "{invalid");
        }
    }

    // npm/cli 7acc3775 test/lib/commands/init.js "using args - no package.json"
    // and "init template - bad package.json": skip missing outputs, not siblings.
    #[test]
    fn workspace_init_registers_only_generated_manifests() {
        for create_last in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let original = r#"{"name":"root","workspaces":["b"]}"#;
            let file = root.join("package.json");
            fs::write(&file, original).unwrap();
            fs::create_dir(root.join("b")).unwrap();
            fs::write(root.join("b/package.json"), r#"{"name":"b"}"#).unwrap();
            let members = vec![root.join("a"), root.join("c")];
            let initialize = |path: &Path| {
                if create_last && path.ends_with("c") {
                    fs::write(path.join("package.json"), r#"{"name":"c"}"#).unwrap();
                }
                Ok(true)
            };
            let result = initialize_packages(root, root, members, true, false, |_| {}, initialize);
            assert_eq!(result.unwrap(), create_last);
            assert!(!root.join("a/package.json").exists());
            if create_last {
                let owner = PackageJson::load(root).unwrap().content;
                assert_eq!(owner["workspaces"], serde_json::json!(["b", "c"]));
            } else {
                assert_eq!(fs::read_to_string(file).unwrap(), original);
            }
        }
    }

    #[test]
    fn initializer_specs_and_arguments() {
        for (input, expected) in [
            ("react-app", "create-react-app@*"),
            ("@npmcli/something", "@npmcli/create-something@*"),
            ("@npmcli@foo", "@npmcli/create@foo"),
            ("@npmcli@next@extra", "@npmcli/create@next"),
            ("@npmcli@@extra", "@npmcli/create"),
            ("@npmcli/something@foo", "@npmcli/create-something@foo"),
            ("npm/something", "npm/create-something"),
            ("tool@owner/pkg", "tool@owner/create-pkg"),
            (
                "@scope/tool@github:owner/pkg#v1",
                "@scope/tool@github:owner/create-pkg#v1",
            ),
            (
                "tool@git+https://github.com/owner/pkg.git#main",
                "tool@git+https://github.com/owner/create-pkg.git#main",
            ),
            ("@npmcli", "@npmcli/create"),
            ("something@next", "create-something@next"),
        ] {
            let args = vec![input.to_owned()];
            assert_eq!(initializer_args(Path::new("."), &args).unwrap(), [expected]);
        }
        for rest in [
            vec!["my-app"],
            vec!["my-path", "--some-option", "some-value"],
        ] {
            let mut args = vec!["react-app".to_owned()];
            args.extend(rest.iter().map(|s| s.to_string()));
            let result = initializer_args(Path::new("."), &args).unwrap();
            assert_eq!(result[0], "create-react-app@*");
            assert_eq!(result[1..], rest);
            assert_eq!(args[0], "react-app");
        }
    }
}
