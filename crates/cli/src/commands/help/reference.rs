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
