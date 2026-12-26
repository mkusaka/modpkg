// Modified Rust port of selected npm CLI commands. See LICENSE.
mod commands {
    pub mod ci;
    pub mod pkg;
    pub mod run_script;
}
mod utils {
    pub mod queryable;
}

fn run() -> Result<(), String> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if let Some((cmd, tail)) = args.split_first() {
        let run_args = match cmd.as_str() {
            "run" | "run-script" => Some(tail),
            "start" | "stop" | "test" | "restart" => Some(args.as_slice()),
            _ => None,
        };
        if let Some(run_args) = run_args {
            let code = commands::run_script::run(run_args)?;
            if code != 0 {
                std::process::exit(code)
            }
            return Ok(());
        }
    }
    let json = args.iter().any(|s| s == "--json");
    args.retain(|s| s != "--json");
    match args.as_slice() {
        [a, rest @ ..] if a == "ci" && !json => commands::ci::ci(rest)?,
        [a] if matches!(a.as_str(), "-v" | "--version") => {
            println!("{}", env!("CARGO_PKG_VERSION"))
        }
        [a] if matches!(a.as_str(), "-h" | "--help") => {
            println!(
                "mod run <script> [-- args...]\nmod ci [--offline] [--cache path]\nmod pkg get [field ...] [--json]"
            )
        }
        [a, b, fields @ ..]
            if a == "pkg" && b == "get" && fields.iter().all(|s| !s.starts_with('-')) =>
        {
            commands::pkg::get(fields, json)?
        }
        _ => return Err("EUSAGE: unsupported command or option. See mod --help".into()),
    }
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("mod error {err}");
        std::process::exit(1)
    }
}
