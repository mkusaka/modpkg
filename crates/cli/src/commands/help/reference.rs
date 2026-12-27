//! Command metadata from npm/cli lib/commands/*.js. See the CLI's Artistic 2.0 license.
use modpkg_cli::base_cmd::Command;
use modpkg_config::definition::reference;
use std::fmt::Write;

type Topic = (&'static str, &'static str, &'static [&'static str], bool);

fn topic(name: &str) -> Option<Topic> {
    Some(match name {
        "completion" => ("Tab Completion for npm", "", &[], false),
        "deprecate" => (
            "Deprecate a version of a package",
            "<package-spec> <message>",
            &["registry", "otp", "dry-run"],
            false,
        ),
        "doctor" => (
            "Check the health of your npm environment",
            "[connection] [registry] [versions] [environment] [permissions] [cache]",
            &["registry"],
            false,
        ),
        "edit" => (
            "Edit an installed package",
            "<pkg>[/<subpkg>...]",
            &["editor"],
            false,
        ),
        "explain" => (
            "Explain installed packages",
            "<package-spec>",
            &["json", "workspace"],
            true,
        ),
        "explore" => (
            "Browse an installed package",
            "<pkg> [ -- <command>]",
            &["shell"],
            false,
        ),
        "get" => (
            "Get a value from the npm configuration",
            "[<key> ...] (See `npm config`)",
            &["long"],
            false,
        ),
        "help" => (
            "Get help on npm",
            "<term> [<terms..>]",
            &["viewer"],
            false,
        ),
        "help-search" => (
            "Search npm help documentation",
            "<text>",
            &["long"],
            false,
        ),
        "ping" => ("Ping npm registry", "", &["registry"], false),
        "prefix" => ("Display prefix", "", &["global"], false),
        "restart" => (
            "Restart a package",
            "[-- <args>]",
            &["ignore-scripts", "script-shell"],
            true,
        ),
        "root" => ("Display npm root", "", &["global"], false),
        "set" => (
            "Set a value in the npm configuration",
            "<key>=<value> [<key>=<value> ...] (See `npm config`)",
            &["global", "location"],
            false,
        ),
        "start" => (
            "Start a package",
            "[-- <args>]",
            &["ignore-scripts", "script-shell"],
            true,
        ),
        "stop" => (
            "Stop a package",
            "[-- <args>]",
            &["ignore-scripts", "script-shell"],
            true,
        ),
        "test" => (
            "Test a package",
            "[-- <args>]",
            &["ignore-scripts", "script-shell"],
            true,
        ),
        "undeprecate" => (
            "Undeprecate a version of a package",
            "<package-spec>",
            &["registry", "otp", "dry-run"],
            false,
        ),
        "whoami" => ("Display npm username", "", &["registry"], false),
        _ => return None,
    })
}

pub(super) fn render(name: &str, markdown: bool) -> Result<Option<String>, String> {
    let Some((description, syntax, params, workspaces)) = topic(name) else {
        return Ok(None);
    };
    let aliases: Vec<_> = crate::utils::cmd_list::NAMES
        .iter()
        .filter_map(|&(alias, cmd)| (name == cmd && alias != cmd).then_some(alias))
        .collect();
    let mut command = Command::new(name, description);
    command.syntax = syntax;
    command.aliases = &aliases;
    let mut options = reference()?;
    let mut definitions = Vec::with_capacity(params.len());
    for &key in params {
        let index = options
            .iter()
            .position(|(d, _)| d.key == key)
            .ok_or_else(|| format!("Missing definition for {key}"))?;
        definitions.push(options.swap_remove(index).0);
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
