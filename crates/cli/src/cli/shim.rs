//! Native embedding counterpart of npm/cli bin/npm-shim.js. The host
//! registers trusted Rust handlers under logical npm entry names. A path
//! from configuration is only a lookup key, never code to load or execute.
use crate::npx;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::Write,
    path::{Path, PathBuf},
};

#[path = "../commands/prefix/global_prefix.rs"]
mod global_prefix;

/// Match global-prefix.js without considering CLI flags or exporting env.
pub fn configured_prefix(
    cwd: &Path,
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<PathBuf, String> {
    global_prefix::load(cwd, vars, &BTreeMap::new()).map(|(_, prefix)| prefix)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bin {
    Npm,
    Npx,
}

impl Bin {
    fn script(self) -> &'static str {
        match self {
            Self::Npm => "npm-cli.js",
            Self::Npx => "npx-cli.js",
        }
    }
}

/// The original argument boundary is available to the embedding host.
/// Use into_native when handing the invocation to the Rust CLI.
#[derive(Debug)]
pub struct Call {
    pub node: OsString,
    pub cli: PathBuf,
    pub bin: Bin,
    pub args: Vec<String>,
}

impl Call {
    pub fn argv(&self) -> impl Iterator<Item = &OsStr> {
        [self.node.as_os_str(), self.cli.as_os_str()]
            .into_iter()
            .chain(self.args.iter().map(OsStr::new))
    }

    pub fn into_native(self) -> npx::Invocation {
        match self.bin {
            Bin::Npm => npx::Invocation {
                argv: self.args,
                warnings: Vec::new(),
            },
            Bin::Npx => npx::normalize(&self.args),
        }
    }
}

type Handler<'a> = Box<dyn FnMut(Call) -> i32 + 'a>;

/// A Windows-style shim for a host embedding multiple native CLI versions.
/// The packaged mod binary always starts its own version directly.
pub struct Host<'a> {
    directory: PathBuf,
    bundled: Handler<'a>,
    global: BTreeMap<PathBuf, Handler<'a>>,
}

impl<'a> Host<'a> {
    pub fn new(directory: PathBuf, bundled: impl FnMut(Call) -> i32 + 'a) -> Self {
        Self {
            directory,
            bundled: Box::new(bundled),
            global: BTreeMap::new(),
        }
    }

    /// Register one exact logical entry point, independently for npm and npx.
    pub fn register(&mut self, cli: PathBuf, handler: impl FnMut(Call) -> i32 + 'a) {
        self.global.insert(cli, Box::new(handler));
    }

    pub fn dispatch(
        &mut self,
        node: OsString,
        bin: Bin,
        args: Vec<String>,
        prefix: Result<PathBuf, String>,
        stderr: &mut impl Write,
    ) -> i32 {
        let prefix = match prefix {
            Ok(path) => path,
            Err(error) => {
                let _ = writeln!(stderr, "{error}");
                let _ = writeln!(stderr, "Could not determine Node.js install directory");
                return 1;
            }
        };
        let global = prefix.join("node_modules/npm/bin").join(bin.script());
        let (cli, handler) = match self.global.get_mut(&global) {
            Some(handler) => (global, handler),
            None => (self.directory.join(bin.script()), &mut self.bundled),
        };
        handler(Call {
            node,
            cli,
            bin,
            args,
        })
    }
}
