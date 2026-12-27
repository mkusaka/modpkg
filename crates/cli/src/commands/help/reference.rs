//! Pinned npm/cli lib/commands metadata. See tools/command-reference.cjs.
use modpkg_cli::base_cmd::Command;
use modpkg_config::definition::reference;
use std::collections::BTreeMap;
use std::fmt::Write;

// Description, syntax, ordered params, workspace support, use for default help.
// Keep local guidance by default for commands with mod-specific policies.
type Topic = (String, String, Vec<String>, bool, bool);

pub(super) fn render(
    name: &str,
    section: Option<u8>,
    explicit: bool,
) -> Result<Option<String>, String> {
    if matches!(name, "trust" | "stage") && (explicit || section == Some(7)) {
        return group(name, section == Some(7)).map(Some);
    }
    let mut topics: BTreeMap<String, Topic> =
        serde_json::from_str(include_str!("topics.json")).map_err(|error| error.to_string())?;
    let Some((description, syntax, params, workspaces, default_help)) = topics.remove(name) else {
        return Ok(None);
    };
    if !explicit && section != Some(7) && !default_help {
        return Ok(None);
    }
    let aliases: Vec<_> = crate::utils::cmd_list::NAMES
        .iter()
        .filter_map(|&(alias, cmd)| (name == cmd && alias != cmd).then_some(alias))
        .collect();
    let mut command = Command::new(name, &description);
    let syntax = syntax.replace('\n', &format!("\nmod {name} "));
    command.syntax = &syntax;
    command.aliases = &aliases;
    let mut options = reference()?;
    let mut definitions = Vec::with_capacity(params.len());
    let markdown = section == Some(7);
    for key in params {
        let index = options
            .iter()
            .position(|(d, _)| d.key == key)
            .ok_or_else(|| format!("Missing definition for {key}"))?;
        let mut definition = options.swap_remove(index).0;
        let mut alternatives = Vec::new();
        for other in definition.exclusive_keys() {
            let index = options
                .iter()
                .position(|(d, _)| d.key == *other)
                .ok_or_else(|| format!("Missing alternative for {key}"))?;
            alternatives.push(options.swap_remove(index).0);
        }
        for other in &alternatives {
            definition.usage.push('|');
            definition.usage.push_str(&other.usage);
        }
        definitions.push(definition);
        if markdown {
            definitions.extend(alternatives);
        }
    }
    command.definitions = Some(&definitions);
    let text = if markdown {
        let mut code = command.synopsis("mod");
        if let Some(aliases) = command.alias_line() {
            write!(code, "\n\n{aliases}").unwrap();
        }
        let mut text = format!("```bash\n{code}\n```");
        if !workspaces {
            text.push_str("\n\nNote: This command is unaware of workspaces.");
        }
        for definition in &definitions {
            text.push_str("\n\n");
            text.push_str(&definition.describe(None));
        }
        text
    } else {
        command.usage("mod", &[], true)
    };
    Ok(Some(text.replace("`npm ", "`mod ")))
}

type Flag = (String, Option<String>);
type Child = (String, String, String, Vec<Flag>);
type Group = (String, bool, Vec<Child>);

fn group(name: &str, markdown: bool) -> Result<String, String> {
    let mut groups: BTreeMap<String, Group> =
        serde_json::from_str(include_str!("subcommands.json")).map_err(|e| e.to_string())?;
    let (title, show_parent, children) = groups
        .remove(name)
        .ok_or_else(|| format!("Missing command group {name}"))?;
    let mut parent = Command::new(name, &title);
    parent.show_parent_usage = show_parent;
    let subs: Vec<_> = children
        .iter()
        .map(|(key, description, syntax, _)| {
            let mut command = Command::new(key, description);
            command.syntax = syntax;
            command
        })
        .collect();
    parent.subcommands = &subs;
    if !markdown {
        return Ok(parent.usage("mod", &[], true));
    }
    let global = reference()?;
    let mut text = String::new();
    let program = parent.synopsis("mod");
    if show_parent {
        write!(text, "```bash\n{program}\n```\n\n").unwrap();
    }
    text.push_str("Note: This command is unaware of workspaces.");
    for (cmd, (_, _, _, flags)) in subs.iter().zip(&children) {
        writeln!(
            text,
            "\n\n### {}\n\n{}\n\n#### Synopsis\n\n```bash\n{}\n```\n\n#### Flags",
            cmd.name,
            cmd.description,
            cmd.synopsis(&program)
        )
        .unwrap();
        for (key, local) in flags {
            let description = match local {
                Some(desc) => desc,
                None => {
                    let (def, _) = global
                        .iter()
                        .find(|(d, _)| &d.key == key)
                        .ok_or_else(|| format!("Missing definition for {key}"))?;
                    &def.description
                }
            };
            write!(text, "\n* `--{key}` {}", description.trim()).unwrap();
        }
    }
    Ok(text)
}

// Bare launchers have no command class. Derive npx examples from exec, as
// npm's documentation generator does. This never invokes either launcher.
pub(super) fn launcher(name: &str) -> Result<String, String> {
    let mut text = String::from("```bash\n");
    if name == "npm" {
        text.push_str("mod\n```\n\nNote: This command is unaware of workspaces.");
    } else {
        let mut topics: BTreeMap<String, Topic> =
            serde_json::from_str(include_str!("topics.json")).map_err(|e| e.to_string())?;
        let (_, syntax, _, _, _) = topics
            .remove("exec")
            .ok_or("Missing exec command documentation")?;
        for line in syntax.lines() {
            writeln!(text, "npx {line}").unwrap();
        }
        text.push_str("```");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn inventory_matches_dispatch_and_local_help() {
        let topics: BTreeMap<String, Topic> =
            serde_json::from_str(include_str!("topics.json")).unwrap();
        let groups: BTreeMap<String, Group> =
            serde_json::from_str(include_str!("subcommands.json")).unwrap();
        let docs: BTreeSet<_> = topics
            .keys()
            .chain(groups.keys())
            .map(String::as_str)
            .collect();
        let commands: BTreeSet<_> = crate::utils::cmd_list::NAMES
            .iter()
            .filter_map(|&(alias, command)| (alias == command).then_some(command))
            .collect();
        let help: BTreeSet<_> = super::super::COMMANDS.iter().map(|row| row.0).collect();
        assert_eq!(commands, docs);
        assert_eq!(commands, help);
    }
}
