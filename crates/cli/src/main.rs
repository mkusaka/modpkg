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
    pub mod cmd_list;
    pub mod error_message;
    pub mod exit_handler;
    pub mod open_url;
    pub mod queryable;
    pub mod reify_output;
    pub mod resolve_allow_scripts;
    pub mod validate_lockfile;
}

fn run(exit: &mut utils::exit_handler::ExitHandler) -> Result<(), String> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    let normalized = utils::cmd_list::normalize(&mut args);
    let options = match args.split_first() {
        Some((cmd, tail)) if matches!(cmd.as_str(), "exec" | "x") => {
            &tail[..utils::cmd_list::exec_options_end(tail)]
        }
        _ => args.as_slice(),
    };
    exit.options(options);
    // Doctor chooses its own one-line failure guidance for silent checks.
    if args.first().is_some_and(|command| command == "doctor") {
        exit.silent = false;
    }
    normalized?;
    match args.as_slice() {
        [] => return commands::help::help(&[]),
        [cmd, rest @ ..] if matches!(cmd.as_str(), "help" | "--help" | "-h") => {
            return commands::help::help(rest);
        }
        [cmd, flag, ..] if matches!(flag.as_str(), "--help" | "-h") => {
            return commands::help::help(std::slice::from_ref(cmd));
        }
        _ => {}
    }
    if matches!(
        args[0].as_str(),
        "install" | "i" | "add" | "update" | "up" | "uninstall" | "remove" | "rm" | "ci"
    ) {
        return match args[0].as_str() {
            cmd if args
                .iter()
                .any(|a| matches!(a.as_str(), "-g" | "--global" | "--location=global")) =>
            {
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
            if code != 0 {
                std::process::exit(code)
            }
            return Ok(());
        }
        if cmd == "completion" {
            return commands::completion::completion(tail);
        }
        if cmd == "help-search" {
            return commands::help::help_search(tail);
        }
        if cmd == "explore" {
            let code = commands::explore::explore(tail)?;
            if code != 0 {
                std::process::exit(code)
            }
            return Ok(());
        }
        if cmd == "init" {
            return commands::init::init(tail, false);
        }
        if matches!(cmd.as_str(), "exec" | "x") {
            let code = commands::exec::exec(tail)?;
            if code != 0 {
                std::process::exit(code)
            }
            return Ok(());
        }
        let run_args = match cmd.as_str() {
            "run" | "run-script" => Some(tail),
            "start" | "stop" | "test" | "restart" => Some(args.as_slice()),
            _ => None,
        };
        if let Some(run_args) = run_args {
            let code = commands::run_script::run(run_args, cmd)?;
            if code != 0 {
                std::process::exit(code)
            }
            return Ok(());
        }
    }
    let json = args.iter().any(|s| s == "--json");
    args.retain(|s| s != "--json");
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
        [a, rest @ ..] if matches!(a.as_str(), "repo" | "docs" | "bugs" | "homepage") => {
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
        [a, b, rest @ ..] if a == "pkg" && b == "fix" => commands::pkg::fix(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "rebuild" | "rb") => {
            commands::rebuild::rebuild(rest, json)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "dedupe" | "ddp" | "find-dupes") => {
            commands::dedupe::dedupe(rest, json, a == "find-dupes")?
        }
        [a, rest @ ..] if matches!(a.as_str(), "prune") => commands::prune::prune(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "cache") => commands::cache::cache(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "version") => {
            commands::version::version(rest, json)?
        }
        [a, rest @ ..] if a == "audit" => {
            let code = commands::audit::audit(rest, json)?;
            if code != 0 {
                std::process::exit(code)
            }
        }
        [a, rest @ ..] if matches!(a.as_str(), "pack") => commands::pack::pack(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "search") => commands::search::search(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "dist-tag") => {
            commands::dist_tag::dist_tag(rest, json)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "whoami") => commands::whoami::whoami(rest, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "ping") => commands::ping::ping(rest, json)?,
        [a, rest @ ..] if a == "query" => {
            let code = commands::query::query(rest, json)?;
            if code != 0 {
                std::process::exit(code)
            }
        }
        [a, rest @ ..] if matches!(a.as_str(), "prefix" | "root") => {
            commands::prefix::display(rest, a == "root")?
        }
        [a, ..] if matches!(a.as_str(), "get" | "set") => commands::config::config(&args, json)?,
        [a, rest @ ..] if matches!(a.as_str(), "outdated") => {
            commands::outdated::outdated(rest, json)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "explain" | "why") => {
            commands::explain::explain(rest, json)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "ls" | "list" | "ll") => {
            commands::ls::ls(rest, json, a == "ll", &mut exit.written)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "view" | "info" | "show" | "v") => {
            commands::view::view(rest, json)?
        }
        [a, rest @ ..] if matches!(a.as_str(), "config") => commands::config::config(rest, json)?,
        [a, b, rest @ ..] if a == "pkg" && b == "set" => commands::pkg::set(rest, json)?,
        [a, b, rest @ ..] if a == "pkg" && b == "delete" => commands::pkg::delete(rest, json)?,
        [a] if matches!(a.as_str(), "-v" | "--version") => {
            println!("{}", env!("CARGO_PKG_VERSION"))
        }
        [a, b, fields @ ..] if a == "pkg" && b == "get" => commands::pkg::get(fields, json)?,
        _ => return Err("EUSAGE: unsupported command or option. See mod --help".into()),
    }
    Ok(())
}

fn main() {
    let mut exit = utils::exit_handler::ExitHandler::default();
    if let Err(err) = run(&mut exit) {
        exit.report(&err);
        std::process::exit(1)
    }
}
