//! npm/cli lib/commands/run.js for single packages and workspaces.
mod dev_engines;
mod diagnostic;
pub(super) mod did_you_mean;
pub(super) mod engines;
use crate::utils::error_message::{terminal_json, terminal_lines};
use modpkg_config::typed_field::js_space;
use modpkg_run_script::{RunOptions, run_foreground_pkg, script_banner};
use serde_json::Value;
use std::{
    io::IsTerminal,
    path::{Path, PathBuf},
};

#[derive(Clone)]
struct Flags<'a> {
    config: &'a modpkg_config::Config,
    local: bool,
    ignore: bool,
    if_present: bool,
    silent: bool,
    json: bool,
    shell: Option<PathBuf>,
    env: std::collections::BTreeMap<String, String>,
}

fn log_color(cfg: &modpkg_config::Config) -> bool {
    match cfg.get("color") {
        Some("always") => true,
        Some("false") => false,
        _ => std::io::stderr().is_terminal(),
    }
}

// Only composite commands share a history between separate dispatches.
// Keep it scoped to a single invocation, never a global or a config value.
pub(super) type NoticeHistory = std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>;

// npm/cli display.js sends run notices to stderr. Deduplication spans all
// workspaces and lifecycle hooks in one command, including a nested restart.
pub(super) fn run_notices(cfg: &modpkg_config::Config) -> impl FnMut(&str) + use<> {
    notices(cfg.get("loglevel"), None, log_color(cfg))
}

fn notices(
    level: Option<&str>,
    history: Option<NoticeHistory>,
    color: bool,
) -> impl FnMut(&str) + use<> {
    let quiet = matches!(level, Some("silent" | "error" | "warn"));
    let verbose = matches!(level, Some("verbose" | "silly"));
    let prefix = if color {
        "\x1b[1mmod\x1b[22m \x1b[96mnotice\x1b[39m \x1b[94mrun\x1b[39m"
    } else {
        "mod notice run"
    };
    let mut seen = std::collections::HashSet::new();
    move |message: &str| {
        if quiet {
            return;
        }
        if !verbose {
            let first = match &history {
                Some(shared) => shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(message.to_owned()),
                None => seen.insert(message.to_owned()),
            };
            if !first {
                return;
            }
        }
        write_log(prefix, "", message);
    }
}

pub(super) fn owner_notices(
    cfg: &modpkg_config::Config,
    history: Option<NoticeHistory>,
) -> impl FnMut(&RunOptions, &Value) + Send + use<> {
    let mut notice = notices(cfg.get("loglevel"), history, log_color(cfg));
    move |opts, pkg| {
        let Some([title, line]) = script_banner(opts, pkg) else {
            return;
        };
        // Arborist reads the raw project manifest for each hook. Build the
        // same display ID as package-json normalization without mutating it.
        match (pkg["name"].as_str(), pkg["version"].as_str()) {
            (Some(name), Some(version)) if !name.is_empty() && !version.is_empty() => {
                notice(&format!("{name}@{version} {}", opts.event));
            }
            _ => notice(&title),
        }
        notice(&line);
    }
}

// Chalk closes styles around line breaks and restores the outer style when
// the text contains its closing sequence. Plain listings borrow the script.
fn listing_style<'a>(
    text: &'a str,
    color: bool,
    open: &str,
    close: &str,
) -> std::borrow::Cow<'a, str> {
    let text = terminal_lines(text);
    if !color || text.is_empty() {
        return text;
    }
    let mut output = String::with_capacity(open.len() + text.len() + close.len());
    output.push_str(open);
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        for part in body.split_inclusive(close) {
            output.push_str(part);
            if part.ends_with(close) {
                output.push_str(open);
            }
        }
        if body.len() != line.len() {
            output.push_str(close);
            output.push('\n');
            output.push_str(open);
        }
    }
    output.push_str(close);
    output.into()
}

// A workspace can be selected by its directory name even if its manifest
// has no name. Run diagnostics use pkg._id || pkg.name, not the selector.
fn package_id(pkg: &Value) -> Result<std::borrow::Cow<'_, str>, String> {
    if let Some(id) = pkg["_id"].as_str().filter(|id| !id.is_empty()) {
        return Ok(id.into());
    }
    // run.js uses _id || name in Chalk and workspace diagnostics. With
    // no _id, String(null) differs from an absent name or an array hole.
    match pkg.get("name") {
        None => Ok("undefined".into()),
        Some(Value::Null) => Ok("null".into()),
        Some(value) => modpkg_package_json::field_label(value),
    }
}

fn list(id: &str, scripts: &serde_json::Map<String, Value>, color: bool) {
    let lifecycle = [
        "prepare",
        "prepublishOnly",
        "prepack",
        "postpack",
        "dependencies",
        "preinstall",
        "install",
        "postinstall",
        "prepublish",
        "publish",
        "postpublish",
        "prerestart",
        "restart",
        "postrestart",
        "prestart",
        "start",
        "poststart",
        "prestop",
        "stop",
        "poststop",
        "pretest",
        "test",
        "posttest",
        "preuninstall",
        "uninstall",
        "postuninstall",
        "preversion",
        "version",
        "postversion",
    ];
    let title = |s| listing_style(s, color, "\x1b[0m\x1b[1m", "\x1b[22m\x1b[0m");
    let id = listing_style(id, color, "\x1b[36m", "\x1b[39m");
    let run = listing_style("mod run", color, "\x1b[34m", "\x1b[39m");
    let (standard, other): (Vec<_>, Vec<_>) = scripts
        .iter()
        .partition(|(name, _)| lifecycle.contains(&name.as_str()));
    if !standard.is_empty() {
        println!("{} included in {id}:", title("Lifecycle scripts"));
        for (name, cmd) in &standard {
            let cmd = listing_style(
                cmd.as_str().unwrap_or_default(),
                color,
                "\x1b[2m",
                "\x1b[22m",
            );
            println!("  {}\n    {cmd}", terminal_lines(name))
        }
    }
    if !other.is_empty() {
        if standard.is_empty() {
            println!("{} available in {id} via `{run}`:", title("Scripts"))
        } else {
            println!("available via `{run}`:")
        }
        for (name, cmd) in other {
            let cmd = listing_style(
                cmd.as_str().unwrap_or_default(),
                color,
                "\x1b[2m",
                "\x1b[22m",
            );
            println!("  {}\n    {cmd}", terminal_lines(name))
        }
    }
}

pub fn run(
    input: &[String],
    command: &str,
    exit: &mut crate::utils::exit_handler::ExitHandler,
) -> Result<i32, String> {
    if let Some(prefix) = crate::utils::cmd_list::missing_project_prefix() {
        // PackageJson.normalize reports the failed manifest open, not
        // chdir. The OS can distinguish a file ancestor from a missing one.
        let file = prefix.join("package.json");
        if file
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotADirectory)
        {
            return Err(crate::utils::error_message::non_directory_manifest(&file));
        }
        return Err(crate::utils::error_message::missing_manifest(&file));
    }
    let selection = super::workspaces::select_for_scripts(input)?;
    let args = &selection.args;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or_else(|| &selection.targets[0].1);
    let mut cli = std::collections::BTreeMap::<String, String>::new();
    let mut typed = super::script_env::TypedOptions::default();
    let mut pos = vec![];
    let mut it = args.iter().peekable();
    while let Some(s) = it.next() {
        match s.as_str() {
            "--quiet" | "-q" => {
                cli.insert("loglevel".into(), "warn".into());
            }
            "--silent" | "-s" => {
                cli.insert("loglevel".into(), "silent".into());
            }
            "--color=always" | "--no-color=always" => {
                cli.insert("color".into(), "always".into());
            }
            "--color" | "--color=true" | "--no-color=false" => {
                cli.insert("color".into(), "true".into());
            }
            "--no-color" | "--no-color=true" | "--color=false" => {
                cli.insert("color".into(), "false".into());
            }
            flag if crate::utils::cmd_list::platform_operand(flag.split('=').next().unwrap()) => {
                let (key, value) = flag[2..].split_once('=').ok_or("EUSAGE: missing value")?;
                let value = if value == "false" { "null" } else { value };
                cli.insert(key.into(), value.into());
            }
            flag if crate::utils::cmd_list::release_operand(flag.split('=').next().unwrap()) => {
                // Release selectors affect package resolution, not the child argv.
                let (key, value) = flag[2..].split_once('=').ok_or("EUSAGE: missing value")?;
                if key == "min-release-age-exclude" {
                    super::script_env::push_kind(&mut cli, key, value.trim_matches(js_space));
                } else {
                    typed.record(key, Some(value));
                }
            }
            flag if crate::utils::cmd_list::install_choice(flag.split('=').next().unwrap()) => {
                let (key, kind) = match flag[2..].split_once('=') {
                    Some((key, value)) => (key, Some(value)),
                    None => (
                        &flag[2..],
                        it.next_if(|next| *next != "--").map(String::as_str),
                    ),
                };
                typed.record(key, kind);
            }
            flag if crate::utils::cmd_list::template_operand(flag.split('=').next().unwrap()) => {
                let (key, value) = match flag[2..].split_once('=') {
                    Some(pair) => pair,
                    None => (&flag[2..], it.next().map_or("", String::as_str)),
                };
                if key == "init-version" {
                    typed.record(key, Some(value));
                } else {
                    cli.insert(key.into(), value.trim_matches(js_space).into());
                }
            }
            "--tag" | "--scope" | "--user-agent" | "--save-prefix" | "--pack-destination" => {
                let value = it
                    .next_if(|arg| crate::utils::cmd_list::string_operand(arg))
                    .cloned()
                    .unwrap_or_default();
                cli.insert(s[2..].to_owned(), value);
            }
            // nopt resets nullable strings to null for --no-* or false.
            // Keep an explicit empty string distinct in the child environment.
            "--no-script-shell" | "--script-shell=false" => {
                cli.insert("script-shell".into(), "null".into());
            }
            "--script-shell" => {
                let value = it
                    .next_if(|arg| *arg != "--")
                    .ok_or("EUSAGE: missing run option value")?;
                let value = if value == "false" { "null" } else { value };
                cli.insert("script-shell".into(), value.into());
            }
            "--node-gyp" | "--loglevel" => {
                cli.insert(
                    s[2..].to_owned(),
                    it.next()
                        .filter(|s| !s.is_empty())
                        .ok_or("EUSAGE: missing run option value")?
                        .clone(),
                );
            }
            s if s.starts_with("--cache=")
                || s.starts_with("--userconfig=")
                || s.starts_with("--globalconfig=")
                || s.starts_with("--registry=")
                || s.starts_with("--location=")
                || s.starts_with("--tag=")
                || s.starts_with("--scope=")
                || s.starts_with("--user-agent=")
                || s.starts_with("--save-prefix=")
                || s.starts_with("--pack-destination=")
                || s.starts_with("--node-gyp=")
                || s.starts_with("--script-shell=")
                || s.starts_with("--loglevel=") =>
            {
                let (key, value) = s[2..].split_once('=').unwrap();
                cli.insert(key.into(), value.into());
            }
            // nopt leaves a lone dash among positional arguments.
            s if s.starts_with('-') && s != "-" && s != "--" => {
                let (option, inline) = s.split_once('=').map_or((s, None), |(k, v)| (k, Some(v)));
                let flag = if let Some(flag) = option.strip_prefix("--") {
                    flag
                } else {
                    let [long] = modpkg_cli::npx::npm_shorthand(&option[1..]) else {
                        return Err(format!("EUSAGE: unsupported run option {s}"));
                    };
                    long.trim_start_matches('-')
                };
                if flag == "package" {
                    super::script_env::push_kind(&mut cli, flag, inline.unwrap_or("true"));
                    continue;
                }
                if flag == "call" || crate::utils::cmd_list::version_operand(option) {
                    cli.insert(flag.into(), inline.unwrap_or_default().into());
                    continue;
                }
                let flag = if flag == "no" { "no-yes" } else { flag };
                if modpkg_config::Config::script_number(flag) {
                    typed.record(flag, inline);
                    continue;
                }
                let key = flag.strip_prefix("no-").unwrap_or(flag);
                if crate::utils::cmd_list::reset_install_choice(option)
                    || matches!(key, "only" | "also" | "audit-level" | "lockfile-version")
                {
                    let value = if flag != key {
                        Some("null")
                    } else {
                        inline.or_else(|| it.next_if(|next| *next != "--").map(String::as_str))
                    };
                    typed.record(key, value);
                    continue;
                }
                if !modpkg_config::Config::script_boolean(key) {
                    return Err(format!("EUSAGE: unsupported run option {s}"));
                }
                typed.check_save_type(option)?;
                // Match nopt's lookahead for lifecycle booleans. Stop
                // at -- so child arguments remain byte-for-byte intact.
                let nullable = matches!(key, "production" | "optional" | "yes");
                let value = inline.or_else(|| {
                    it.next_if(|next| {
                        matches!(next.as_str(), "true" | "false") || (nullable && *next == "null")
                    })
                    .map(String::as_str)
                });
                if nullable && value == Some("null") {
                    cli.insert(key.into(), "null".into());
                    continue;
                }
                // nopt splits --boolean=value into two tokens. A plain
                // non-boolean is positional, even when it names the event.
                let positional = matches!(
                    key,
                    "if-present" | "ignore-scripts" | "dry-run" | "json" | "parseable"
                );
                let enabled = match value {
                    Some("false") => false,
                    None | Some("true") => true,
                    Some(arg) if positional && (!arg.starts_with('-') || arg == "-") => {
                        pos.push(arg.to_owned());
                        true
                    }
                    _ => return Err(format!("EUSAGE: unsupported run option {s}")),
                };
                cli.insert(key.into(), (enabled == (flag == key)).to_string());
            }
            "--" => {
                pos.extend(it.cloned());
                break;
            }
            _ => pos.push(s.clone()),
        }
    }
    let cfg = typed.load(prefix, &mut cli, &selection)?;
    // A missing script reaches the outer exit handler before run_selected
    // can emit a shellout status. Use the same loaded npmrc and CLI options.
    exit.configure_output(&cfg);
    crate::base_cmd::validate_cli(&cfg, &[], |message| eprintln!("mod warn {message}"))?;
    super::script_env::report_legacy(&cfg, args);
    crate::base_cmd::warn_force(&cfg);
    run_with_exit(input, command, selection, &pos, cfg, None, exit)
}

// npm checks the owner on each npm.exec. The install-test wrappers first
// dispatch to install/ci, then dispatch to test which itself invokes run.
// Report each pair together, reloading the owner between the phases.
pub(super) fn check_script_developer(
    pkg: &Value,
    cfg: &modpkg_config::Config,
    command: &str,
) -> Result<(), String> {
    let wrapped = matches!(
        command,
        "start" | "stop" | "restart" | "test" | "install-test" | "install-ci-test"
    );
    dev_engines::check_command(pkg, cfg, wrapped, None)
}

// Composite install commands invoke test on the same npm instance. Keep
// their workspace selection and loaded configuration without reparsing the
// installation arguments as script names or child arguments.
pub(super) fn run_selected(
    input: &[String],
    command: &str,
    selection: super::workspaces::Selection,
    pos: &[String],
    cfg: modpkg_config::Config,
    history: Option<NoticeHistory>,
) -> Result<i32, String> {
    // Composite commands always supply a script. Only direct listing can
    // set the outer handler's JSON output state.
    let mut exit = crate::utils::exit_handler::ExitHandler::default();
    run_with_exit(input, command, selection, pos, cfg, history, &mut exit)
}

fn run_with_exit(
    input: &[String],
    command: &str,
    selection: super::workspaces::Selection,
    pos: &[String],
    cfg: modpkg_config::Config,
    history: Option<NoticeHistory>,
    exit: &mut crate::utils::exit_handler::ExitHandler,
) -> Result<i32, String> {
    crate::base_cmd::validate_extension_source(&cfg)?;
    let global = cfg.get("global") == Some("true") || cfg.get("location") == Some("global");
    let check = |pkg: &Value| check_script_developer(pkg, &cfg, command);
    // npm.js checks the project before run.js calls setWorkspaces. An
    // empty selection must not hide a developer requirement on the owner.
    let selected = selection.workspace_prefix.is_some();
    let configured = cfg.get("workspaces") == Some("true") || !cfg.get_all("workspace").is_empty();
    if !global && (selected || configured && super::workspaces::requested(input, &cfg)?) {
        super::workspaces::configured(input, &cfg, selected)?;
        let root = selection
            .workspace_prefix
            .as_deref()
            .unwrap_or_else(|| &selection.targets[0].1);
        if let Ok(mut pkg) = super::pkg::load_for_normalize(root)
            && pkg.content.get("devEngines").is_some()
            && pkg.normalize().is_ok()
        {
            check(&pkg.content)?;
        }
    }
    let selection = selection.script_targets(input, &cfg)?;
    let prefix = selection
        .workspace_prefix
        .as_deref()
        .unwrap_or(&selection.targets[0].1);
    let json = cfg.get("json") == Some("true");
    let parseable = cfg.get("parseable") == Some("true");
    let env = if pos.is_empty() {
        Default::default()
    } else {
        super::script_env::script_env_for_selection(
            &cfg,
            prefix,
            command,
            selection.workspace_prefix.is_some(),
        )
    };
    let flags = Flags {
        config: &cfg,
        local: selection.workspace_prefix.is_none() && !global,
        if_present: cfg.get("if-present") == Some("true"),
        ignore: cfg.get("ignore-scripts") == Some("true"),
        silent: cfg.get("loglevel") == Some("silent"),
        json,
        shell: cfg.script_shell().map(PathBuf::from),
        env,
    };
    let mut notice = notices(cfg.get("loglevel"), history, log_color(&cfg));
    let mut aggregate = Vec::new();
    let mut bare_root = None;
    let mut status = 0;
    let mut failed_listing = false;
    let count = selection.targets.len();
    for (index, (mut workspace, root)) in selection.targets.into_iter().enumerate() {
        let last = index + 1 == count;
        let mut manifest = super::pkg::load_for_normalize(&root)?;
        // checkDevEngines ignores normalization failures. run.js then
        // reports the original error before looking up any scripts.
        manifest.normalize()?;
        if workspace.is_none() && !global {
            check(&manifest.content)?;
        }
        let mut pkg = manifest.content;
        // get-workspaces.js stores the raw root name as a Map key. run.js
        // tests its truthiness before converting it to a JSON or text key.
        let name = &pkg["name"];
        let is_root = selection.workspace_prefix.as_ref() == Some(&root);
        let unkeyed = is_root
            && (name.is_null() || name == false || name == "" || name.as_f64() == Some(0.0));
        if is_root
            && pos.is_empty()
            && (json || parseable)
            && !flags.silent
            && !unkeyed
            && !name.is_string()
        {
            workspace = Some(modpkg_package_json::field_label(name)?.into_owned());
        }
        if pos.first().is_none_or(|event| event != "length")
            && let Some(Value::Array(items)) = pkg.get_mut("scripts")
        {
            // normalize.js deletes non-string entries without shifting later
            // keys. JSON preserves the holes, Object.entries skips them.
            let items = std::mem::take(items);
            if pos.is_empty() && json {
                if flags.silent {
                    continue;
                }
                let scripts = Value::Array(items);
                if unkeyed {
                    bare_root = Some(scripts);
                    continue;
                }
                if let Some(name) = workspace {
                    aggregate.push((name, scripts));
                    continue;
                }
                println!("{}", terminal_json(&format!("{scripts:#}")));
                return Ok(status);
            }
            pkg["scripts"] = Value::Object(
                items
                    .into_iter()
                    .enumerate()
                    .filter(|(_, value)| value.is_string())
                    .map(|(index, value)| (index.to_string(), value))
                    .collect(),
            );
        }
        if pos.is_empty() {
            // RunScript.#list calls Object.entries before testing silent.
            if pkg.get("scripts").is_some_and(Value::is_null) {
                if json && !flags.silent {
                    failed_listing = true;
                    break;
                }
                return Err(NULL_SCRIPTS.into());
            }
            if flags.silent {
                continue;
            }
            let mut scripts = pkg
                .get_mut("scripts")
                .and_then(Value::as_object_mut)
                .map(std::mem::take)
                .unwrap_or_default();
            super::pkg::order_properties(&mut scripts);
            if json {
                if unkeyed {
                    bare_root = Some(Value::Object(scripts));
                } else if let Some(name) = workspace {
                    aggregate.push((name, Value::Object(scripts)));
                } else {
                    crate::utils::exit_handler::print_json_object(scripts)?;
                    return Ok(status);
                }
                continue;
            }
            if scripts.is_empty() {
                continue;
            }
            if parseable {
                let prefix = workspace
                    .as_ref()
                    .filter(|_| !unkeyed)
                    .map(|s| format!("{s}:"))
                    .unwrap_or_default();
                // run.js trims once per package. A command's trailing CR
                // and the next entry's separator also form a display CRLF.
                let mut block = String::new();
                for (name, cmd) in &scripts {
                    if !block.is_empty() {
                        block.push('\n');
                    }
                    block.push_str(&prefix);
                    block.push_str(name);
                    block.push(':');
                    block.push_str(cmd.as_str().unwrap_or_default());
                }
                let block = block.trim_matches(js_space);
                println!("{}", terminal_lines(block));
            } else {
                let color = cfg.color_for_tty(std::io::stdout().is_terminal());
                list(&package_id(&pkg)?, &scripts, color);
                if !last {
                    println!();
                }
            }
            continue;
        }
        let outcome = run_at(&root, &pkg, &pos[0], &pos[1..], &flags, &mut notice);
        if workspace.is_none() {
            let code = outcome?.map_or(0, |failure| failure.code);
            // Single-package failures reach npm's shellout error handler.
            // Workspace failures are caught in the command and only set status.
            if json && code != 0 {
                crate::utils::exit_handler::report_shellout_exit(code);
            }
            return Ok(code);
        }
        let color = log_color(&cfg);
        let code = workspace_failure(&root, &pkg, &pos[0], outcome, flags.silent, color)?;
        let Some(code) = code else {
            continue;
        };
        // npm uses an output separator outside its log-level filter.
        if !last {
            eprintln!();
        }
        status = code;
    }
    if json && pos.is_empty() && !flags.silent {
        let overwritten = print_workspace_scripts(bare_root, aggregate, failed_listing)?;
        if failed_listing {
            if overwritten && cfg.get("loglevel") != Some("error") {
                exit.json_overwrite_warning_color = Some(log_color(&cfg));
            }
            exit.written = true;
            return Err(NULL_SCRIPTS.into());
        }
    }
    Ok(status)
}

fn print_workspace_scripts(
    bare_root: Option<Value>,
    aggregate: Vec<(String, Value)>,
    failed: bool,
) -> Result<bool, String> {
    // display.js merges buffered objects, but the first array wins.
    let mut output = match bare_root {
        Some(Value::Object(mut scripts)) => {
            use modpkg_cli::display::array_index;
            let indexed = aggregate
                .iter()
                .enumerate()
                .all(|(i, (key, _))| array_index(key).map(|n| n as usize) == Some(i + 1));
            let members = aggregate.len();
            scripts.extend(aggregate);
            super::pkg::order_properties(&mut scripts);
            if indexed && scripts.contains_key("0") {
                crate::utils::exit_handler::print_indexed_json(scripts, members)?;
                return Ok(false);
            }
            Value::Object(scripts)
        }
        Some(array) => array,
        None => modpkg_cli::display::keyed_json(aggregate),
    };
    // display.js getJsonBuffer adds an error only to object results.
    let mut overwritten = false;
    if failed && output.is_object() {
        overwritten = output.get("error").is_some_and(|v| v != "");
        output = crate::utils::exit_handler::merge_error([output], None, NULL_SCRIPTS, "");
    }
    println!("{}", terminal_json(&format!("{output:#}")));
    Ok(overwritten)
}

fn workspace_failure(
    root: &Path,
    pkg: &Value,
    event: &str,
    outcome: Result<Option<ScriptFailure>, String>,
    silent: bool,
    color: bool,
) -> Result<Option<i32>, String> {
    let (code, detail) = match outcome {
        Ok(None) => return Ok(None),
        Ok(Some(failure)) => (failure.code, Ok(failure.command)),
        Err(e) => (1, Err(e)),
    };
    let missing = detail
        .as_ref()
        .err()
        .and_then(|message| crate::utils::error_message::missing_file(message));
    let code = if missing.is_some() {
        crate::utils::exit_handler::missing_errno()
    } else {
        code
    };
    if !silent {
        let id = package_id(pkg)?;
        let log = |key: &str, message: &str| workspace_error(color, key, message);
        log(
            "",
            &format!("Lifecycle script `{event}` failed with error:"),
        );
        if let Some((syscall, path, _)) = missing {
            log("code", "ENOENT");
            log("syscall", syscall);
            log("path", path);
            log("errno", &code.to_string());
        } else if detail.is_ok() {
            log("code", &code.to_string());
            log("path", &root.to_string_lossy());
        }
        log("workspace", &id);
        log("location", &root.to_string_lossy());
        match (&detail, missing) {
            (Ok(command), _) => {
                log("", "command failed");
                log("command", command);
            }
            (Err(message), Some((_, _, summary))) => {
                log("enoent", summary);
                log("enoent", &crate::utils::error_message::describe(message).1);
                log("enoent", "");
            }
            (Err(message), None) => log("", message),
        }
    }
    Ok(Some(code))
}

fn workspace_error(color: bool, key: &str, message: &str) {
    let prefix = if color {
        "\x1b[1mmod\x1b[22m \x1b[31merror\x1b[39m"
    } else {
        "mod error"
    };
    let title = if key.is_empty() {
        String::new()
    } else if color {
        format!(" \x1b[94m{key}\x1b[39m")
    } else {
        format!(" {key}")
    };
    // util.formatWithOptions colors a numeric exit status as a number.
    if color
        && matches!(key, "code" | "errno")
        && let Ok(code) = message.parse::<i32>()
    {
        eprintln!("{prefix}{title} \x1b[33m{code}\x1b[39m");
    } else {
        write_log(prefix, &title, message);
    }
}

fn write_log(prefix: &str, title: &str, message: &str) {
    // npm uses the same terminal formatter for script listings, notices
    // and workspace errors. Escape controls without changing child input.
    for safe in terminal_lines(message).split('\n') {
        if safe.is_empty() {
            eprintln!("{prefix}{title}");
        } else {
            eprintln!("{prefix}{title} {safe}");
        }
    }
}

// Sanitize before the diagnostic enters an error, log or JSON response.
// The command is rendered from the actual failed invocation, never from
// a later package.json read or an expanded child environment.
pub(super) fn owner_diagnostic(opts: &RunOptions, pkg: &Value) -> String {
    let clean: String = failure_command(opts, pkg)
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    crate::utils::error_message::redact(&clean).into_owned()
}

struct ScriptFailure {
    code: i32,
    command: String,
}

// Render promise-spawn's command diagnostic for the hook that failed.
// This string is never evaluated by a shell.
fn failure_command(opts: &RunOptions, pkg: &Value) -> String {
    let shell = opts
        .script_shell
        .clone()
        .unwrap_or_else(modpkg_run_script::default_shell);
    let script = modpkg_run_script::script_command(opts, pkg).unwrap_or_default();
    diagnostic::render(&shell.to_string_lossy(), script, &opts.args)
}

// Preserve nopt's repeated dependency filters in the nested child's
// environment. Including dev cancels a new production default, but never
// clears NODE_ENV inherited from the outer invocation.
fn restart_options(flags: &mut Flags<'_>, options: &[(String, Option<String>)], color: bool) {
    if options.is_empty() {
        return;
    }
    let mut typed = super::script_env::TypedOptions::default();
    for (key, value) in options {
        typed.record(key, value.as_deref());
    }
    let mut cli = std::collections::BTreeMap::new();
    let invalid = typed.apply(&mut cli);
    let level = flags.env.get("npm_config_loglevel").map(String::as_str);
    if !flags.silent && level.or_else(|| flags.config.get("loglevel")) != Some("error") {
        super::script_env::report_invalid_with_switches(invalid, &[], color);
    }
    let mut layers = None;
    for (key, mut value) in cli {
        let name = format!("npm_config_{}", key.replace('-', "_"));
        // Normalize typed values before set-envs.js compares defaults.
        let changed = match key.as_str() {
            key if modpkg_config::typed_field::npm_number(key) => {
                let layers = layers.get_or_insert_with(|| flags.config.display_layers());
                let defaults = &layers[&modpkg_config::Source::Default];
                let default = defaults[key].as_i64().map(|n| n.to_string());
                if value == "null" {
                    value.clear();
                } else if let Some(number) = modpkg_config::typed_field::number(&value) {
                    let number = Value::Number(number);
                    value = modpkg_package_json::field_label(&number)
                        .unwrap_or_default()
                        .into_owned();
                } else if let Some(inf) = modpkg_config::typed_field::infinite_number(&value) {
                    value = inf.into();
                }
                value != default.as_deref().unwrap_or_default()
            }
            "init-version" => {
                let Some(version) = modpkg_node_semver::valid(&value) else {
                    continue;
                };
                value = version;
                value != "1.0.0"
            }
            "install-strategy" => value != "hoisted",
            "access" | "lockfile-version" | "audit-level" => {
                if value == "null" {
                    value.clear();
                }
                !value.is_empty()
            }
            _ if value.is_empty() => continue,
            _ => true,
        };
        if changed || flags.env.contains_key(&name) || std::env::var_os(&name).is_some() {
            flags.env.insert(name, value);
        }
    }
    let has_dev = |key: &str| {
        flags
            .env
            .get(key)
            .is_some_and(|s| s.split("\n\n").any(|item| item == "dev"))
    };
    if has_dev("npm_config_omit") && !has_dev("npm_config_include") {
        flags.env.insert("NODE_ENV".into(), "production".into());
    }
}

// The implicit restart runs a second npm CLI for start. Interpret only
// explicit boolean and display settings, keeping the validated shell and paths intact.
fn restart_start_args(args: &mut Vec<String>, flags: &mut Flags<'_>) -> Result<bool, String> {
    let mut color = None;
    let mut save_type = None;
    let mut options = Vec::new();
    let mut it = std::mem::take(args).into_iter().peekable();
    let mut ignore = false;
    let mut exported = std::collections::BTreeMap::new();
    let mut strings = std::collections::BTreeMap::new();
    while let Some(arg) = it.next() {
        if crate::utils::cmd_list::is_separator(&arg) {
            args.extend(it);
            break;
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        // Only the implicit start is another CLI invocation. Consume its
        // config operands before the inner argument separator.
        let next = it.peek().map(String::as_str);
        let key = flag.strip_prefix("--no-").or(flag.strip_prefix("--"));
        // nopt's [null, String] platform overrides accept option-shaped
        // operands. Keep the nested separator available to start.
        let platform = match key {
            Some("cpu") => Some("npm_config_cpu"),
            Some("os") => Some("npm_config_os"),
            Some("libc") => Some("npm_config_libc"),
            _ => None,
        };
        if let Some(name) = platform {
            let negated = flag.starts_with("--no-");
            let operand = inline
                .map(str::to_owned)
                .or_else(|| it.next_if(|value| !crate::utils::cmd_list::is_separator(value)));
            let value = match operand.as_deref() {
                None | Some("true") => !negated,
                Some("false") => negated,
                Some(raw) => {
                    let value = raw.trim_matches(js_space);
                    if value == "null" {
                        strings.insert(name, ("", String::new()));
                    } else {
                        strings.insert(name, ("null", value.to_owned()));
                    }
                    continue;
                }
            };
            let value = if value { "true" } else { "" };
            strings.insert(name, ("", value.to_owned()));
            continue;
        }
        let string = match key {
            Some("init-type") => Some(("npm_config_init_type", "commonjs")),
            Some("init-license") => Some(("npm_config_init_license", "")),
            Some("tag") => Some(("npm_config_tag", "latest")),
            Some("scope") => Some(("npm_config_scope", "")),
            Some("save-prefix") => Some(("npm_config_save_prefix", "^")),
            Some("pack-destination") => Some(("npm_config_pack_destination", ".")),
            Some("preid") => Some(("npm_config_preid", "")),
            Some("message") => Some(("npm_config_message", "%s")),
            _ if flag == "-m" => Some(("npm_config_message", "%s")),
            Some("tag-version-prefix") => Some(("npm_config_tag_version_prefix", "v")),
            _ => None,
        };
        if let Some((name, default)) = string
            && let Some((value, width)) = crate::utils::cmd_list::string_value(flag, inline, next)
        {
            strings.insert(name, (default, value.trim_matches(js_space).to_owned()));
            if width == 2 {
                let _ = it.next();
            }
            continue;
        }
        if matches!(flag, "--package" | "--call" | "-c") {
            if inline.is_none() {
                let _ = it.next_if(|arg| crate::utils::cmd_list::run_exec_operand(flag, arg));
            }
            continue;
        }
        if let Some(key) = key
            && (matches!(
                key,
                "depth"
                    | "logs-max"
                    | "install-strategy"
                    | "lockfile-version"
                    | "audit-level"
                    | "access"
            ) || crate::utils::cmd_list::registry_fetch_key(key))
        {
            // Positive options consume even a flag-shaped operand. A
            // negated choice or nullable depth can still bind a matching
            // literal. A negated plain Number binds only a Boolean.
            let negated = flag.starts_with("--no-");
            let numeric = modpkg_config::typed_field::npm_number(key);
            let accepts = |v: &str| {
                !negated
                    || matches!(v, "true" | "false")
                    || (!numeric || key == "depth")
                        && super::config::invalid_requirement(key, v).is_none()
            };
            let value = match inline {
                Some(v) if accepts(v) => Some(v.to_owned()),
                Some(v) => {
                    args.push(v.to_owned());
                    None
                }
                None => it.next_if(|v| !crate::utils::cmd_list::is_separator(v) && accepts(v)),
            };
            let value = match (negated, value.as_deref()) {
                (true, None | Some("true")) if numeric && key != "depth" => Some("0".to_owned()),
                (true, None | Some("true")) => Some("false".to_owned()),
                (true, Some("false")) | (false, None) if numeric => Some("1".to_owned()),
                (true, Some("false")) => Some("true".to_owned()),
                _ => value,
            };
            options.push((key.to_owned(), value));
            continue;
        }
        if matches!(flag, "--omit" | "--include" | "--init-version") {
            let value = inline
                .map(str::to_owned)
                .or_else(|| it.next_if(|arg| !crate::utils::cmd_list::is_separator(arg)));
            let key = match flag {
                "--omit" => "omit",
                "--include" => "include",
                _ => "init-version",
            };
            options.push((key.to_owned(), value));
            continue;
        }
        let valid = |level: &str| {
            matches!(
                level,
                "silent" | "error" | "warn" | "notice" | "http" | "info" | "verbose" | "silly"
            )
        };
        let level = match (flag, inline) {
            ("--silent" | "-s", None) => Some("silent".to_owned()),
            ("--quiet" | "-q", None) => Some("warn".to_owned()),
            ("--loglevel", Some(value)) if valid(value) => Some(value.to_owned()),
            ("--loglevel", None) => it.next_if(|value| valid(value)),
            (_, None) => crate::utils::cmd_list::log_shorthand(flag).map(str::to_owned),
            _ => None,
        };
        if let Some(level) = level {
            flags.silent = level == "silent";
            flags.env.insert("npm_config_loglevel".into(), level);
            continue;
        }
        if matches!(flag, "--color" | "--no-color") {
            let next = it.next_if(|value| {
                inline.is_none() && matches!(value.as_str(), "true" | "false" | "always")
            });
            color = match inline.or(next.as_deref()) {
                Some("always") => Some("always"),
                value @ (None | Some("true" | "false")) => {
                    let enabled = (flag == "--color") != (value == Some("false"));
                    Some(if enabled { "true" } else { "false" })
                }
                _ => {
                    args.push(arg);
                    continue;
                }
            };
            continue;
        }
        // npm's yes option defaults to null. An explicit false is exported
        // as an empty string, while null resets earlier nested answers.
        let yes = matches!(flag, "--yes" | "--no-yes" | "-y" | "--no" | "-n");
        let reset = yes && inline.is_none() && it.next_if(|v| v == "null").is_some();
        if reset || (yes && inline == Some("null")) {
            let name = "npm_config_yes";
            exported.remove(name);
            if flags.env.contains_key(name) || std::env::var_os(name).is_some() {
                flags.env.insert(name.into(), String::new());
            }
            continue;
        }
        // The nested CLI checks even explicitly disabled save types for
        // conflicts before starting any of the start lifecycle scripts.
        let _ = super::install::checked_save_type(flag, &mut save_type)?;
        let export = match key {
            _ if yes => Some("npm_config_yes"),
            Some("allow-same-version") => Some("npm_config_allow_same_version"),
            Some("commit-hooks") => Some("npm_config_commit_hooks"),
            Some("git-tag-version") => Some("npm_config_git_tag_version"),
            Some("sign-git-commit") => Some("npm_config_sign_git_commit"),
            Some("sign-git-tag") => Some("npm_config_sign_git_tag"),
            Some("progress") => Some("npm_config_progress"),
            Some("unicode") => Some("npm_config_unicode"),
            Some("workspaces-update") => Some("npm_config_workspaces_update"),
            Some("ignore-scripts" | "if-present") => None,
            Some("foreground-scripts") => Some("npm_config_foreground_scripts"),
            Some("all") => Some("npm_config_all"),
            Some("dry-run") => Some("npm_config_dry_run"),
            Some("init-private") => Some("npm_config_init_private"),
            Some("prefer-offline") => Some("npm_config_prefer_offline"),
            Some("prefer-online") => Some("npm_config_prefer_online"),
            Some("package-lock") => Some("npm_config_package_lock"),
            Some("format-package-lock") => Some("npm_config_format_package_lock"),
            Some("save") => Some("npm_config_save"),
            Some("save-dev") => Some("npm_config_save_dev"),
            Some("save-prod") => Some("npm_config_save_prod"),
            Some("save-optional") => Some("npm_config_save_optional"),
            Some("save-peer") => Some("npm_config_save_peer"),
            Some("engine-strict") => Some("npm_config_engine_strict"),
            _ if flag == "-D" => Some("npm_config_save_dev"),
            _ if flag == "-P" => Some("npm_config_save_prod"),
            _ if flag == "-O" => Some("npm_config_save_optional"),
            _ if flag == "--desc" => Some("npm_config_description"),
            Some("description") => Some("npm_config_description"),
            Some("diff-ignore-all-space") => Some("npm_config_diff_ignore_all_space"),
            Some("diff-name-only") => Some("npm_config_diff_name_only"),
            Some("diff-no-prefix") => Some("npm_config_diff_no_prefix"),
            Some("diff-text") => Some("npm_config_diff_text"),
            Some("link") => Some("npm_config_link"),
            Some("bin-links") => Some("npm_config_bin_links"),
            Some("rebuild-bundle") => Some("npm_config_rebuild_bundle"),
            Some("audit") => Some("npm_config_audit"),
            Some("timing") => Some("npm_config_timing"),
            Some("fund") => Some("npm_config_fund"),
            Some("update-notifier") => Some("npm_config_update_notifier"),
            Some("omit-lockfile-registry-resolved") => {
                Some("npm_config_omit_lockfile_registry_resolved")
            }
            _ if flag == "-S" => Some("npm_config_save"),
            Some("save-exact") => Some("npm_config_save_exact"),
            Some("save-bundle") => Some("npm_config_save_bundle"),
            Some("package-lock-only") => Some("npm_config_package_lock_only"),
            Some("install-links") => Some("npm_config_install_links"),
            Some("legacy-peer-deps") => Some("npm_config_legacy_peer_deps"),
            Some("strict-peer-deps") => Some("npm_config_strict_peer_deps"),
            Some("strict-allow-scripts") => Some("npm_config_strict_allow_scripts"),
            Some("strict-npmrc") => Some("npm_config_strict_npmrc"),
            Some("offline") => Some("npm_config_offline"),
            Some("prefer-dedupe") => Some("npm_config_prefer_dedupe"),
            _ if flag == "-E" => Some("npm_config_save_exact"),
            _ if flag == "-B" => Some("npm_config_save_bundle"),
            Some("json") => Some("npm_config_json"),
            Some("parseable") => Some("npm_config_parseable"),
            Some("long") => Some("npm_config_long"),
            _ if flag == "-a" => Some("npm_config_all"),
            _ if flag == "-p" => Some("npm_config_parseable"),
            _ if flag == "-l" => Some("npm_config_long"),
            _ => {
                args.push(arg);
                continue;
            }
        };
        let value = match inline {
            Some("true") => true,
            Some("false") => false,
            // nopt splits --boolean=value before looking for true or false.
            // Other plain operands remain positional for the start script.
            Some(value) if !value.starts_with('-') || value == "-" => {
                args.push(value.to_owned());
                true
            }
            None => it
                .next_if(|s| matches!(s.as_str(), "true" | "false"))
                .is_none_or(|s| s == "true"),
            _ => {
                args.push(arg);
                continue;
            }
        };
        let negated = flag.starts_with("--no-") || matches!(flag, "--no" | "-n");
        let enabled = value != negated;
        if let Some(name) = export {
            if name == "npm_config_json" {
                flags.json = enabled;
            }
            exported.insert(name, enabled);
        } else if key == Some("ignore-scripts") {
            ignore = enabled;
        } else {
            flags.if_present = enabled;
        }
    }
    if save_type.is_some() {
        super::install::validate_save_types(flags.config, save_type)?;
    }
    let warning_color = match color {
        Some("always") => true,
        Some("true") => std::io::stderr().is_terminal(),
        Some(_) => false,
        None => log_color(flags.config),
    };
    restart_options(flags, &options, warning_color);
    for (key, (default, value)) in strings {
        if value != default || flags.env.contains_key(key) || std::env::var_os(key).is_some() {
            flags.env.insert(key.into(), value);
        }
    }
    let mut display = None;
    for (key, enabled) in exported {
        // npm's default-on switches export false as an empty string.
        // Returning to true only needs an override for a lower config
        // layer. An empty variable from the outer CLI stays inherited.
        let default_on = match key {
            "npm_config_commit_hooks" => Some("commit-hooks"),
            "npm_config_git_tag_version" => Some("git-tag-version"),
            "npm_config_workspaces_update" => Some("workspaces-update"),
            "npm_config_progress" | "npm_config_unicode" => {
                let option = key.trim_start_matches("npm_config_");
                let layers = display.get_or_insert_with(|| flags.config.display_layers());
                let defaults = &layers[&modpkg_config::Source::Default];
                (defaults[option].as_bool() == Some(true)).then_some(option)
            }
            "npm_config_package_lock" => Some("package-lock"),
            "npm_config_format_package_lock" => Some("format-package-lock"),
            "npm_config_save" => Some("save"),
            "npm_config_description" => Some("description"),
            "npm_config_bin_links" => Some("bin-links"),
            "npm_config_rebuild_bundle" => Some("rebuild-bundle"),
            "npm_config_audit" => Some("audit"),
            "npm_config_fund" => Some("fund"),
            "npm_config_update_notifier" => Some("update-notifier"),
            _ => None,
        };
        if let Some(option) = default_on {
            use modpkg_config::Source::{Builtin, Environment, Global, Project, User};
            let inherited = [Environment, Project, User, Global, Builtin]
                .into_iter()
                .find_map(|source| flags.config.get_all_at(source, option).last());
            if enabled && inherited.is_none_or(|value| value != "false") {
                continue;
            }
        }
        if default_on.is_some()
            || key == "npm_config_yes"
            || enabled
            || flags.env.contains_key(key)
            || std::env::var_os(key).is_some()
        {
            let value = if enabled { "true" } else { "" };
            flags.env.insert(key.into(), value.into());
        }
    }
    // Nested arguments cannot re-enable hooks suppressed by the caller.
    if ignore {
        flags.ignore = true;
        flags
            .env
            .insert("npm_config_ignore_scripts".into(), "true".into());
    }
    let Some(color) = color else {
        return Ok(log_color(flags.config));
    };
    let enabled = |tty| color == "always" || color == "true" && tty;
    let stdout = enabled(std::io::stdout().is_terminal());
    flags
        .env
        .insert("COLOR".into(), u8::from(stdout).to_string());
    let key = "npm_config_color";
    let default = std::env::var("NO_COLOR")
        .ok()
        .is_none_or(|value| value.is_empty() || value == "0");
    let changed = color == "always" || (color == "true") != default;
    if changed || flags.env.contains_key(key) || std::env::var_os(key).is_some() {
        let value = if color == "false" { "" } else { color };
        flags.env.insert(key.into(), value.into());
    }
    Ok(enabled(std::io::stderr().is_terminal()))
}

const NULL_SCRIPTS: &str = "Cannot convert undefined or null to object";

fn run_at(
    root: &Path,
    pkg: &Value,
    event: &str,
    args: &[String],
    flags: &Flags<'_>,
    notice: &mut dyn FnMut(&str),
) -> Result<Option<ScriptFailure>, String> {
    // The destructuring default in run.js only replaces undefined. Both
    // implicit events read a property before the hasOwnProperty check.
    if pkg.get("scripts").is_some_and(Value::is_null) {
        if matches!(event, "env" | "restart") {
            return Err(format!(
                "Cannot read properties of null (reading '{event}')"
            ));
        }
        return Err(NULL_SCRIPTS.into());
    }
    // An array owns a non-enumerable length, even after normalize.js
    // deletes all its elements. run-script-pkg skips zero and tries to
    // trim any positive length after printing the event notice.
    if event == "length"
        && let Some(items) = pkg["scripts"].as_array()
    {
        if items.is_empty() {
            return Ok(None);
        }
        let [title, _] = modpkg_run_script::command_banner(pkg, event, "", &[]);
        notice(&title);
        return Err("cmd.trim is not a function".into());
    }
    let mut main = RunOptions::new(root, event);
    let mut restart = false;
    if pkg["scripts"].get(event).is_none()
        || (matches!(event, "env" | "restart") && pkg["scripts"][event] == "")
    {
        match event {
            "restart" => restart = true,
            "env" => {
                let windows = crate::utils::is_windows::is_windows_shell(
                    cfg!(windows),
                    std::env::var("MSYSTEM").ok().as_deref(),
                    std::env::var("TERM").ok().as_deref(),
                );
                main.cmd = Some(if windows { "SET" } else { "env" }.into());
            }
            _ if flags.if_present => return Ok(None),
            _ => {
                let suggestions = did_you_mean::suggest(pkg, event);
                let workspace = if flags
                    .env
                    .get("npm_config_local_prefix")
                    .is_some_and(|prefix| Path::new(prefix) != root)
                {
                    format!(" --workspace={}", package_id(pkg)?)
                } else {
                    String::new()
                };
                return Err(format!(
                    "Missing script: \"{event}\"{suggestions}\n\nTo see a list of scripts, run:\n  mod run{workspace}"
                ));
            }
        }
    }
    main.args = args.to_vec();
    let events = if flags.ignore {
        vec![main]
    } else {
        vec![
            RunOptions::new(root, &format!("pre{event}")),
            main,
            RunOptions::new(root, &format!("post{event}")),
        ]
    };
    for mut opts in events {
        // The npm implementation shells out to npm stop/start. Keep both
        // lifecycles in this process to avoid an npm dependency.
        if restart && opts.event == "restart" {
            // Display only. Dispatch the children directly and never evaluate
            // this description or its arguments as shell text.
            let script = "mod stop --if-present && mod start";
            let [title, line] = modpkg_run_script::command_banner(pkg, event, script, args);
            notice(&title);
            notice(&line);
            let prefix = flags
                .env
                .get("npm_config_local_prefix")
                .map(Path::new)
                .unwrap_or(root);
            let mut start_args = opts.args;
            for command in ["stop", "start"] {
                let mut nested = flags.clone();
                let (ignore, optional) = flags
                    .config
                    .restart_policy(prefix, &mut nested.env)
                    .map_err(|e| e.to_string())?;
                nested.ignore |= ignore;
                nested.if_present = command == "stop" || optional;
                nested
                    .env
                    .insert("INIT_CWD".into(), root.to_string_lossy().into_owned());
                // Each nested invocation reads its own package.json. Keep the
                // original manifest for the outer postrestart hook.
                let mut manifest = super::pkg::load_for_normalize(root)?;
                nested.env.insert("npm_command".into(), command.into());
                let mut color = log_color(flags.config);
                let forwarded = if command == "start" {
                    color = restart_start_args(&mut start_args, &mut nested)?;
                    start_args.as_slice()
                } else {
                    &[]
                };
                // Each command has its own notice history in npm.
                let level = nested.env.get("npm_config_loglevel").map(String::as_str);
                let level = level.or_else(|| flags.config.get("loglevel"));
                manifest.normalize()?;
                if flags.local {
                    dev_engines::check_command(
                        &manifest.content,
                        flags.config,
                        true,
                        Some((level, color)),
                    )?;
                }
                let mut child_notice = notices(level, None, color);
                let outcome = run_at(
                    root,
                    &manifest.content,
                    command,
                    forwarded,
                    &nested,
                    &mut |line| {
                        if !nested.silent {
                            child_notice(line);
                        }
                    },
                );
                // Both the child in its implicit workspace and the enclosing
                // restart report failures, each with its own log level.
                if !nested.local && prefix != root {
                    let code = workspace_failure(
                        root,
                        &manifest.content,
                        command,
                        outcome,
                        nested.silent,
                        color,
                    )?;
                    let Some(code) = code else {
                        continue;
                    };
                    let shell = flags
                        .shell
                        .clone()
                        .unwrap_or_else(modpkg_run_script::default_shell);
                    let command = diagnostic::render(&shell.to_string_lossy(), script, args);
                    return Ok(Some(ScriptFailure { code, command }));
                }
                // A local implicit restart runs two nested CLIs. Each
                // reports its own failure before the outer shellout exit.
                if nested.local
                    && let Err(message) = &outcome
                    && message.starts_with("Missing script: ")
                {
                    crate::utils::exit_handler::report_nested_script_error(
                        message,
                        nested.json,
                        nested.silent,
                    );
                    return Ok(Some(ScriptFailure {
                        code: 1,
                        command: format!("mod {command}"),
                    }));
                }
                if let Some(failure) = outcome? {
                    if nested.local && nested.json {
                        crate::utils::exit_handler::report_shellout_exit(failure.code);
                    }
                    return Ok(Some(failure));
                }
            }
            continue;
        }
        opts.inherit = true;
        opts.script_shell.clone_from(&flags.shell);
        opts.env.clone_from(&flags.env);
        let Some([title, line]) = script_banner(&opts, pkg) else {
            continue;
        };
        notice(&title);
        notice(&line);
        let result = run_foreground_pkg(&opts, pkg).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound
                && flags.config.get("global") != Some("true")
                && flags.config.get("location") != Some("global")
                && flags.config.source("script-shell") == Some(modpkg_config::Source::Cli)
                && !flags.config.interpolated("script-shell")
                && let Some(shell) = opts.script_shell.as_deref()
            {
                return crate::utils::error_message::missing_shell(shell, root);
            }
            error.to_string()
        })?;
        if result.code != 0 {
            return Ok(Some(ScriptFailure {
                code: result.code,
                command: failure_command(&opts, pkg),
            }));
        }
    }
    Ok(None)
}
