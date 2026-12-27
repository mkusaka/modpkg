//! Standalone pacote command. It is not part of the mod distribution.
use modpkg_pacote::bin::{self, fetch};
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
    let output = bin::main(
        &args,
        &home,
        io::stdout().is_terminal(),
        |conf, cmd, spec| {
            let root = env::current_dir().map_err(|e| e.to_string())?;
            fetch(
                &root,
                conf,
                &env::vars().collect(),
                cmd,
                spec,
                &mut io::stdout().lock(),
            )
        },
    );
    if let Some(value) = output.stdout {
        if let Some(text) = value.as_str() {
            println!("{text}");
        } else {
            println!("{value}");
        }
    }
    for message in output.stderr {
        eprintln!("{message}");
    }
    output.exit_code.map_or(ExitCode::SUCCESS, ExitCode::from)
}
