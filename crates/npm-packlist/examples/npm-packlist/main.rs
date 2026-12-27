//! Standalone port of npm-packlist/test/utils/bin.js.
mod args;

fn main() -> std::io::Result<()> {
    let argv: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = argv.iter().map(String::as_str).collect();
    print!("{}", args::run(&std::env::current_dir()?, &args)?);
    Ok(())
}
