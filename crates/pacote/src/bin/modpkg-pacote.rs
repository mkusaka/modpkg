//! Cargo-only executable. Share the same entry point as the existing example.
#[path = "../../examples/pacote.rs"]
mod standalone;

fn main() -> std::process::ExitCode {
    standalone::main()
}
