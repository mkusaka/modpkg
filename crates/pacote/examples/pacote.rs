//! Standalone pacote command. It is not part of the mod distribution.
use modpkg_pacote::bin::{USAGE, fetch, parse, run};
use std::{
    env,
    io::{self, IsTerminal},
    process::ExitCode,
};

pub fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let home = env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    let conf = parse(&args, &home);
    let result = run(&conf, io::stdout().is_terminal(), |cmd, spec| {
        let root = env::current_dir().map_err(|e| e.to_string())?;
        fetch(
            &root,
            &conf,
            &env::vars().collect(),
            cmd,
            spec,
            &mut io::stdout().lock(),
        )
    });
    match result {
        Ok(Some(value)) => {
            if let Some(text) = value.as_str() {
                println!("{text}")
            } else {
                println!("{value}")
            }
        }
        Ok(None) => {}
        Err(message) if message.starts_with("bad command: ") => eprintln!("{message}\n{USAGE}"),
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
