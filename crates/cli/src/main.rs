// Modified Rust port of selected npm CLI commands. See LICENSE.
mod base_cmd;
mod commands {
    pub mod access;
    pub mod audit;
    pub mod cache;
    pub mod ci;
    pub mod completion;
    pub mod config;
    pub mod dedupe;
    pub mod deprecate;
    pub mod diff;
    pub mod dist_tag;
    pub mod doctor;
    pub mod edit;
    pub mod exec;
    pub mod explain;
    pub mod explore;
    pub mod fund;
    pub mod global;
    pub mod help;
    pub mod init;
    pub mod install;
    pub mod install_scripts;
    pub mod install_test;
    pub mod link;
    pub mod login;
    pub mod logout;
    pub mod ls;
    pub mod org;
    pub mod outdated;
    pub mod owner;
    pub mod pack;
    pub mod patch;
    pub mod ping;
    pub mod pkg;
    pub mod prefix;
    pub mod profile;
    pub mod prune;
    pub mod publish;
    pub mod query;
    pub mod rebuild;
    pub mod repo;
    pub mod run_script;
    pub mod sbom;
    pub mod script_env;
    pub mod search;
    pub mod stage;
    pub mod team;
    pub mod token;
    pub mod trust;
    pub mod unpublish;
    pub mod version;
    pub mod view;
    pub mod whoami;
    pub mod workspaces;
}
mod utils {
    pub mod ci_info;
    pub mod cmd_list;
    pub mod exit_handler;
    pub mod is_windows;
    pub mod key_values;
    pub mod open_url;
    pub mod queryable;
    pub mod reify_output;
    pub mod resolve_allow_scripts;
    pub mod validate_lockfile;
    pub use modpkg_cli::error_message;
}

fn non_ascii_dash(c: char) -> bool {
    matches!(
        c,
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}'
    )
}

// Only echo ordinary command words. terminal() escapes C0/C1 controls,
// except spacing and SGR sequences, so exclude spacing and '[' here.
fn command_character(c: char) -> bool {
    c.is_alphanumeric()
        || "-_:".contains(c)
        || non_ascii_dash(c)
        || (c.is_control() && !matches!(c, '\t' | '\n' | '\x0b' | '\r'))
}

fn warn_non_ascii_dash(args: &[String]) {
    use modpkg_cli::display::Display;

    let mut invalid = Vec::new();
    for pair in args.windows(2) {
        if pair[0].starts_with('-') {
            continue;
        }
        let arg = pair[1].as_str();
        if arg.starts_with(non_ascii_dash) {
            invalid.push(arg);
        }
    }
    if !invalid.is_empty() {
        let values = invalid.join(", ");
        let message = "Argument starts with non-ascii dash, this is probably invalid:";
        let mut display = Display::new(std::io::stdout(), std::io::stderr());
        let _ = display.load("mod", "error", false);
        let _ = display.log("error", "arg", &format!("{message} {values}"));
    }
}

fn run(exit: &mut utils::exit_handler::ExitHandler) -> Result<(), String> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if utils::cmd_list::take_version(&mut args, &mut exit.versions) {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let normalized = utils::cmd_list::normalize(&mut args);
    let end = match args.split_first() {
        Some((cmd, tail)) if matches!(cmd.as_str(), "exec" | "x") => {
            1 + utils::cmd_list::exec_options_end(tail)
        }
        _ => args.iter().position(|s| s == "--").unwrap_or(args.len()),
    };
    exit.options(&args[..end]);
    // Doctor chooses its own one-line failure guidance for silent checks.
    if args.first().is_some_and(|command| command == "doctor") {
        exit.silent = false;
    }
    let ordinary_command = normalized?;
    if !exit.silent {
        warn_non_ascii_dash(&args[..end]);
    }
    let usage = utils::cmd_list::usage_requested(&args[..end]);
    exit.configure(&mut args, end)?;
    if exit.versions {
        return commands::version::version(&[], exit.json, exit.silent);
    }
    match args.as_slice() {
        [] => {
            exit.status = 1;
            return commands::help::help(&[]);
        }
        [cmd, ..]
            if !cmd.is_empty()
                && !cmd.starts_with('-')
                && cmd.chars().all(command_character)
                && utils::cmd_list::deref(cmd).is_none() =>
        {
            exit.status = 1;
            commands::help::unknown_command(cmd, exit.json);
            return Ok(());
        }
        [cmd, rest @ ..] if cmd == "stage" && usage => {
            if let Some(action) = utils::cmd_list::stage_action(rest) {
                return commands::help::subcommand_usage(cmd, action);
            }
            return commands::help::command_usage(cmd);
        }
        [cmd, ..] if usage => return commands::help::command_usage(cmd),
        [cmd, rest @ ..] if matches!(cmd.as_str(), "help" | "--help" | "-h") => {
            return commands::help::help(rest);
        }
        _ => {}
    }
    if matches!(
        args[0].as_str(),
        "install" | "i" | "add" | "update" | "up" | "uninstall" | "remove" | "rm" | "ci"
    ) {
        return match args[0].as_str() {
            cmd if utils::cmd_list::global_requested(&args[1..]) => {
                commands::global::run(cmd, &args[1..])
            }
            "ci" => commands::ci::ci(&args[1..]),
            "uninstall" | "remove" | "rm" => commands::install::install("uninstall", &args[1..]),
            "update" | "up" => commands::install::install("update", &args[1..]),
            _ => commands::install::install("install", &args[1..]),
        };
    }
    if let Some((cmd, tail)) = args.split_first() {
        if matches!(
            cmd.as_str(),
            "it" | "install-test" | "install-ci-test" | "cit" | "clean-install-test" | "sit"
        ) {
            let code = commands::install_test::install_test(
                tail,
                !matches!(cmd.as_str(), "it" | "install-test"),
            )?;
            exit.status = code;
            return Ok(());
        }
        if cmd == "config" {
            return commands::config::config(cmd, tail, ordinary_command.as_deref());
        }
        if cmd == "prune" {
            return commands::prune::prune(tail, exit.json);
        }
        if matches!(cmd.as_str(), "dedupe" | "ddp" | "find-dupes") {
            return commands::dedupe::dedupe(tail, exit.json, cmd == "find-dupes");
        }
        if matches!(cmd.as_str(), "prefix" | "root") {
            return commands::prefix::display(tail, cmd == "root");
        }
        if cmd == "pkg" {
            return commands::pkg::execute(tail, exit.json);
        }
        if utils::cmd_list::checks_cli_options(cmd) {
            let unknown = utils::cmd_list::cli_unknowns(cmd, tail);
            if !unknown.is_empty() {
                let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
                let cfg = modpkg_config::Config::load(&cwd).map_err(|e| e.to_string())?;
                base_cmd::validate_cli(&cfg, &unknown, |warning| {
                    if !exit.silent {
                        eprintln!("mod warn {warning}");
                    }
                })?;
            }
        }
        if matches!(cmd.as_str(), "get" | "set") {
            return commands::config::config(cmd, &args, None);
        }
        if cmd == "completion" {
            return commands::completion::completion(tail);
        }
        if cmd == "help-search" {
            return commands::help::help_search(tail);
        }
        if matches!(cmd.as_str(), "ls" | "list" | "ll") {
            exit.status = commands::ls::ls(tail, exit, cmd == "ll")?;
            return Ok(());
        }
        // Let project-aware reads resolve json from the same configuration as
        // their registry and workspace options, preserving operands after --.
        if matches!(cmd.as_str(), "view" | "info" | "show" | "v") {
            return commands::view::view(tail, &mut exit.json);
        }
        if cmd == "ping" {
            return commands::ping::ping(tail, &mut exit.json);
        }
        if cmd == "search" {
            return commands::search::search(tail, &mut exit.json);
        }
        if cmd == "outdated" {
            return commands::outdated::outdated(tail, &mut exit.json);
        }
        if cmd == "query" {
            // Query sets JSON unconditionally before workspace validation.
            exit.json = true;
            exit.status = commands::query::query(tail, &mut exit.json)?;
            return Ok(());
        }
        if matches!(cmd.as_str(), "explain" | "why") {
            // Keep the raw operands, including literals after --, and share
            // the exit handler's last-option-wins JSON selection.
            return commands::explain::explain(tail, exit);
        }
        if cmd == "explore" {
            let code = commands::explore::explore(tail)?;
            exit.status = code;
            return Ok(());
        }
        if cmd == "init" {
            return commands::init::init(tail, exit);
        }
        if matches!(cmd.as_str(), "exec" | "x") {
            let code = commands::exec::exec(tail, exit)?;
            exit.status = code;
            return Ok(());
        }
        let outcome = match cmd.as_str() {
            "run" | "run-script" => Some(commands::run_script::run(tail, cmd, exit)),
            "start" | "stop" | "test" | "restart" => {
                let stage = modpkg_cli::base_cmd::Command::lifecycle(cmd);
                stage.exec(tail, |_, forwarded| {
                    commands::run_script::run(forwarded, cmd, exit)
                })
            }
            _ => None,
        };
        if let Some(result) = outcome {
            exit.status = result?;
            return Ok(());
        }
    }
    let json = if matches!(args[0].as_str(), "pack" | "cache" | "rebuild") {
        let mut literal = false;
        args.retain(|arg| {
            literal |= arg == "--";
            if literal {
                return true;
            }
            !matches!(
                arg.as_str(),
                "--json"
                    | "--json=true"
                    | "--json=false"
                    | "--no-json"
                    | "--no-json=true"
                    | "--no-json=false"
            )
        });
        exit.json
    } else {
        let json = args.iter().any(|s| s == "--json");
        args.retain(|s| s != "--json");
        json
    };
    match args.as_slice() {
        [a, rest @ ..]
            if matches!(
                a.as_str(),
                "install-scripts" | "approve-scripts" | "deny-scripts"
            ) =>
        {
            commands::install_scripts::run(a, rest, json)?
        }
        [a, rest @ ..] if a == "stage" => commands::stage::stage(rest, json)?,
        [a, rest @ ..] if a == "trust" => commands::trust::trust(rest, json)?,
        [a, rest @ ..] if a == "unpublish" => commands::unpublish::unpublish(rest)?,
        [a, rest @ ..] if a == "publish" => commands::publish::publish(rest, json)?,
        [a, rest @ ..] if a == "fund" => commands::fund::fund(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "repo" | "docs" | "bugs") => {
            commands::repo::repo(a, rest, json)?
        }
        [a, rest @ ..] if a == "access" => commands::access::access(rest, json)?,
        [a, rest @ ..] if a == "org" => commands::org::org(rest, json)?,
        [a, rest @ ..] if a == "team" => commands::team::team(rest, json)?,
        [a, rest @ ..] if a == "token" => commands::token::token(rest, json)?,
        [a, rest @ ..] if a == "owner" => commands::owner::owner(rest, json)?,
        [a, rest @ ..] if a == "profile" => commands::profile::profile(rest, json)?,
        [a, rest @ ..] if a == "diff" => commands::diff::diff(rest)?,
        [a, rest @ ..] if matches!(a.as_str(), "deprecate" | "undeprecate") => {
            commands::deprecate::deprecate(a, rest)?
        }
        [a, rest @ ..] if a == "patch" => commands::patch::patch(rest)?,
        [a, rest @ ..] if a == "login" => commands::login::login(rest)?,
        [a, rest @ ..] if a == "logout" => commands::logout::logout(rest)?,
        [a, rest @ ..] if a == "doctor" => commands::doctor::doctor(rest, json)?,
        [a, rest @ ..] if a == "edit" => commands::edit::edit(rest)?,
        [a, rest @ ..] if a == "link" => commands::link::link(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "sbom") => commands::sbom::sbom(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "rebuild" | "rb") => {
            commands::rebuild::rebuild(rest)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "cache") => commands::cache::cache(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "version") => {
            commands::version::version(rest, json, exit.silent)?
        }
        [a, rest @ ..] if a == "audit" => {
            let code = commands::audit::audit(rest, json)?;
            exit.status = code;
        }
        [a, rest @ ..] if matches!(a.as_str(), "pack") => commands::pack::pack(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "dist-tag") => {
            commands::dist_tag::dist_tag(rest, json)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "whoami") => commands::whoami::whoami(rest, json)?,
        [a] if matches!(a.as_str(), "-v" | "--version") => {
            println!("{}", env!("CARGO_PKG_VERSION"))
        }
        _ => return Err("EUSAGE: unsupported command or option. See mod --help".into()),
    }
    Ok(())
}

fn main() {
    let mut exit = utils::exit_handler::ExitHandler::default();
    let result = run(&mut exit);
    let code = exit.finish(result);
    modpkg_libnpmexec::release_locks_on_exit();
    if code != 0 {
        std::process::exit(code);
    }
}
