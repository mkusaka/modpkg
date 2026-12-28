//! Port of pacote/lib/util/npm.js. The caller chooses the package manager,
//! Node executable and process runner. There is no implicit executable lookup.
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::Command;

pub struct Invocation<'a> {
    pub node: &'a str,
    pub bin: &'a str,
    pub args: &'a [&'a str],
    pub cwd: &'a Path,
    pub env: &'a BTreeMap<String, String>,
    pub message: &'a str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Completion {
    pub code: Option<i32>,
    pub signal: Option<String>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RunResult {
    pub cmd: String,
    pub args: Vec<String>,
    pub message: String,
    pub completion: Completion,
}

impl Invocation<'_> {
    /// Supply a runner explicitly, just as a Git fetcher takes a preparer.
    /// Keep arguments separate even for JavaScript entry points.
    pub fn run_with(
        &self,
        spawn: impl FnOnce(&mut Command) -> io::Result<Completion>,
    ) -> io::Result<RunResult> {
        let js = self.bin.ends_with(".js");
        let cmd = if js { self.node } else { self.bin };
        let mut args = Vec::new();
        if js {
            args.push(self.bin.to_owned());
        }
        args.extend(self.args.iter().map(|arg| (*arg).to_owned()));
        let mut command = Command::new(cmd);
        command
            .args(&args)
            .current_dir(self.cwd)
            .env_clear()
            .envs(self.env);
        let completion = spawn(&mut command)?;
        Ok(RunResult {
            cmd: cmd.into(),
            args,
            message: self.message.into(),
            completion,
        })
    }
}
