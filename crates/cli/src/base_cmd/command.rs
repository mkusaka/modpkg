//! Command metadata and lifecycle delegation from npm/cli lib/base-cmd.js
//! and lib/lifecycle-cmd.js. Rendering never requires loading a project.
use modpkg_config::definition::Definition;
use std::fmt::Write;

pub struct Command<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub syntax: &'a str,
    pub params: &'a [&'a str],
    pub aliases: &'a [&'a str],
    pub definitions: Option<&'a [Definition]>,
    pub show_parent_usage: bool,
    pub subcommands: &'a [Command<'a>],
    lifecycle: bool,
}

impl<'a> Command<'a> {
    pub fn new(name: &'a str, description: &'a str) -> Self {
        Self {
            name,
            description,
            syntax: "",
            params: &[],
            aliases: &[],
            definitions: None,
            show_parent_usage: true,
            subcommands: &[],
            lifecycle: false,
        }
    }

    pub fn lifecycle(name: &'a str) -> Self {
        Self {
            lifecycle: true,
            syntax: "[-- <args>]",
            ..Self::new(name, "")
        }
    }

    pub fn synopsis(&self, program: &str) -> String {
        format!("{program} {} {}", self.name, self.syntax)
            .trim_end()
            .to_owned()
    }

    pub fn usage(&self, program: &str, globals: &[Definition], descriptions: bool) -> String {
        let mut out = format!("{}\n\nUsage:", self.description);
        if self.show_parent_usage {
            write!(out, "\n{}", self.synopsis(program)).unwrap();
        }
        if !self.subcommands.is_empty() {
            let parent = format!("{program} {}", self.name);
            for sub in self.subcommands {
                write!(out, "\n{}", sub.synopsis(&parent)).unwrap();
            }
            out.push_str("\n\nSubcommands:");
            for (index, sub) in self.subcommands.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                write!(out, "\n  {}", sub.name).unwrap();
                if !sub.description.is_empty() {
                    write!(out, "\n    {}", sub.description).unwrap();
                }
            }
            write!(
                out,
                "\n\nRun \"{parent} <subcommand> --help\" for more info on a subcommand."
            )
            .unwrap();
        }
        if self.definitions.is_some() || !self.params.is_empty() {
            let defs: Vec<_> = match self.definitions {
                Some(local) => local.iter().collect(),
                None => self
                    .params
                    .iter()
                    .filter_map(|key| globals.iter().find(|d| d.key == *key))
                    .collect(),
            };
            out.push_str("\n\nOptions:");
            let mut width = 0;
            for def in &defs {
                let option = format!("[{}]", def.usage);
                let len = option.encode_utf16().count();
                if width == 0 || width + len > 80 {
                    out.push('\n');
                    width = 0;
                } else {
                    out.push(' ');
                    width += 1;
                }
                out.push_str(&option);
                width += len;
            }
            if defs.is_empty() {
                out.push('\n');
            } else if descriptions {
                out.push('\n');
                for def in defs {
                    if let Some(line) = def.description.trim().lines().next() {
                        let short = def
                            .usage
                            .split_once("|--")
                            .map(|(flag, _)| flag)
                            .filter(|s| s.len() == 2 && s.starts_with('-'));
                        let flag = short.map(|s| format!("{s}|")).unwrap_or_default();
                        writeln!(out, "\n  {flag}--{}\n    {line}", def.key).unwrap();
                    }
                }
            }
        }
        if let Some(aliases) = self.alias_line() {
            write!(out, "\n\n{aliases}").unwrap();
        }
        let name = self.name;
        write!(out, "\n\nRun \"{program} help {name}\" for more info").unwrap();
        out
    }

    pub fn alias_line(&self) -> Option<String> {
        match self.aliases {
            [] => None,
            [only] => Some(format!("alias: {only}")),
            many => Some(format!("aliases: {}", many.join(", "))),
        }
    }

    /// A metadata-only command has no action. Lifecycle commands invoke run
    /// with the event before the original arguments and return its result.
    pub fn exec<R>(
        &self,
        args: &[String],
        dispatch: impl FnOnce(&str, &[String]) -> R,
    ) -> Option<R> {
        if !self.lifecycle {
            return None;
        }
        let mut forwarded = Vec::with_capacity(args.len() + 1);
        forwarded.push(self.name.to_owned());
        forwarded.extend_from_slice(args);
        Some(dispatch("run", &forwarded))
    }

    /// The run command owns workspace selection, including implicit members.
    pub fn exec_workspaces<R>(
        &self,
        args: &[String],
        dispatch: impl FnOnce(&str, &[String]) -> R,
    ) -> Option<R> {
        self.exec(args, dispatch)
    }
}
