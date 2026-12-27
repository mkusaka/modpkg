//! Native equivalent of the standalone npm/node-semver utility.
mod args;
fn main() -> std::process::ExitCode {
    let argv: Vec<_> = std::env::args().skip(1).collect();
    let (code, out, err) = args::run(&argv.iter().map(String::as_str).collect::<Vec<_>>());
    print!("{out}");
    eprint!("{err}");
    code.into()
}
