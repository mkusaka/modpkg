//! Terminal help for the implemented portion of npm/cli lib/commands/help.js.
//! An installed manual tree takes precedence over the embedded usage text.
mod manual;
mod reference;
mod search;
mod usage;
pub(super) use manual::completion;
pub(super) const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "link",
        "[package-or-directory...] [--prefix path] [--save] [-w workspace]",
        "Link a directory or an existing global package. No install scripts are run.",
    ),
    (
        "login",
        "[--registry url] [--scope name]",
        "Start a registry web login.",
    ),
    (
        "logout",
        "[--registry url] [--scope name]",
        "Revoke registry credentials and remove them from the user configuration.",
    ),
    (
        "doctor",
        "[versions|environment|registry|permissions|cache]",
        "Check local tool versions, directory readability and registry connectivity.",
    ),
    (
        "edit",
        "<package> [--editor command]",
        "Open an installed directory and rebuild it on editor success.",
    ),
    (
        "patch",
        "add <package> | commit <directory> | update <selector> [--to version] | ls | rm <selector>",
        "Edit or inspect registry text patches. Update rebases onto a new version without changing node_modules.",
    ),
    ("ll", "[package...]", "Show the detailed dependency tree."),
    (
        "approve-scripts",
        "<package...>",
        "Approve selected package scripts.",
    ),
    (
        "deny-scripts",
        "<package...>",
        "Deny selected package scripts.",
    ),
    ("install-scripts", "[ls]", "Inspect install script policy."),
    ("completion", "", "Print the Bash completion script."),
    (
        "install",
        "[package...] [--save-dev] [--save-exact] [--package-lock-only] [--offline] [--ignore-scripts] [--install-strategy hoisted|shallow|nested|linked]\n  mod install -g <package> [--prefix path]",
        "Install project dependencies or add packages. This can run scripts and update both manifest and lockfile.",
    ),
    (
        "ci",
        "[--offline] [--cache path] [--ignore-scripts]",
        "Install from a compatible lockfile. This replaces the installed tree.",
    ),
    (
        "uninstall",
        "<package...> [--offline]",
        "Remove project dependencies and update the lockfile.",
    ),
    (
        "update",
        "[package...] [--offline]",
        "Update dependencies within the requested ranges.",
    ),
    (
        "prune",
        "[--dry-run] [--json]",
        "Remove extraneous packages.",
    ),
    (
        "dedupe",
        "[--dry-run] [--package-lock-only] [--json]",
        "Remove compatible nested duplicates using the lockfile.",
    ),
    (
        "find-dupes",
        "[--json]",
        "Preview deduplication without changing files.",
    ),
    (
        "rebuild",
        "[package...] [--ignore-scripts] [--json]",
        "Rebuild installed packages and link their executables.",
    ),
    (
        "ls",
        "[package...] [--all] [--depth n] [--package-lock-only] [--omit type] [--link] [-w name] [--json]",
        "Inspect the local dependency tree.",
    ),
    (
        "explain",
        "<package-or-path> [-w name] [--json]",
        "Show why a package is installed.",
    ),
    (
        "query",
        "<selector> [--package-lock-only]",
        "Query dependencies with a subset of npm selectors.",
    ),
    (
        "outdated",
        "[package...] [--all] [--long] [--json]",
        "Compare installed packages with registry versions.",
    ),
    (
        "audit",
        "[fix] [--dry-run] [--package-lock-only] [--audit-level level] [--json]",
        "Send package names and versions to the audit registry for advisory reporting. Fix supports in-range upgrades with unchanged dependencies.",
    ),
    (
        "run",
        "[script] [--if-present] [--ignore-scripts] [--script-shell path] [--silent] [-- args...]",
        "List or run scripts. Arguments after -- go to the main script only.",
    ),
    (
        "test",
        "[--ignore-scripts] [-- args...]",
        "Run the test lifecycle.",
    ),
    ("start", "[-- args...]", "Run the start lifecycle."),
    ("stop", "[-- args...]", "Run the stop lifecycle."),
    (
        "restart",
        "[-- args...]",
        "Run the restart lifecycle or stop followed by start.",
    ),
    (
        "install-test",
        "[package...] [--offline]",
        "Install and then run the test lifecycle.",
    ),
    (
        "install-ci-test",
        "[--offline]",
        "Run a frozen install and then test.",
    ),
    (
        "exec",
        "[--yes] [--package=name] -- <command> [args...]\n  mod exec -c <script>",
        "Run a local executable or shell command. Use -- before the command to pass flags through. With --yes, missing registry packages are installed in the exec cache under the configured script policy.",
    ),
    (
        "init",
        "[initializer] [--yes] [--scope name] [--init-private] [-w path] [--include-workspace-root]",
        "Initialize package manifests or invoke an installed create-* package. Workspace initialization registers paths without installing dependencies.",
    ),
    (
        "pkg",
        "get [field...] [--json]\n  mod pkg set <key=value...> [--json] [--force]\n  mod pkg delete <field...>\n  mod pkg fix",
        "Inspect, edit or normalize package.json.",
    ),
    (
        "unpublish",
        "[package-spec] (--dry-run | --registry url) [--force]",
        "Remove one version from an explicit registry. Removing the whole package or its last version requires --force. Workspace removal requires --force and exact member versions. Operations run sequentially, so a later failure leaves earlier removals in place.",
    ),
    (
        "stage",
        "list [package] | view <id> | download <id> | publish [directory] | approve <id> | reject <id> [--registry url] [--dry-run]",
        "Inspect staged packages. Approval publishes a package and rejection deletes its record. Registry changes require explicit --registry.",
    ),
    (
        "trust",
        "list [package] [--json]\n  mod trust <github|gitlab|circleci> [package] [provider options] [--allow-publish] [--allow-stage-publish] [--dry-run | --yes --registry url]\n  mod trust revoke [package] --id value [--dry-run | --registry url]",
        "Manage trusted publishers. GitHub uses --repo and --file, GitLab uses --project and --file. CircleCI uses --org-id, --project-id, --pipeline-definition-id and --vcs-origin.",
    ),
    (
        "publish",
        "[directory|tarball] [--workspaces | -w name] (--dry-run | --registry url) [--tag name] [--access public|restricted] [--ignore-scripts] [--json]",
        "Preview a package or upload to an explicit registry. Directory previews run lifecycle scripts unless disabled. Tarballs skip all hooks. Workspace uploads skip private packages and run sequentially. Earlier uploads remain published if a later one fails.",
    ),
    (
        "pack",
        "[package-spec...] [--dry-run] [--pack-destination path] [--global-ignore-file path] [--ignore-scripts] [--json]",
        "Pack local directories, local tarballs or registry packages. Directory dry runs can execute lifecycle scripts.",
    ),
    (
        "version",
        "[version|major|minor|patch|premajor|preminor|prepatch|prerelease|from-git] [--preid id] [--ignore-scripts] [--git-tag-version] [-w name] [--save]",
        "Show versions or update the local package and lockfile. Git commits and tags require an explicit --git-tag-version outside workspace mode. Use --save for existing workspace lock entries.",
    ),
    (
        "view",
        "[package] [field...] [--json]",
        "Read package metadata from the registry.",
    ),
    (
        "search",
        "<terms...> [--json]",
        "Search the configured registry.",
    ),
    (
        "diff",
        "--diff <directory-or-tarball> [--diff <directory-or-tarball>] [--diff-name-only] [--diff-unified n] [paths...]",
        "Compare the packable contents of local packages. One --diff option compares against this project.",
    ),
    (
        "access",
        "list packages [user-or-team] | list collaborators [package] | get status [package]\n  mod access set status=public|private [package]\n  mod access set mfa=none|publish|automation [package]\n  mod access grant <read-only|read-write> <org:team> [package]\n  mod access revoke <org:team> [package]",
        "Inspect or change package access. Use --dry-run to preview changes. Writes require --registry.",
    ),
    (
        "org",
        "ls <org> [user] | set <org> <user> [role] | rm <org> <user>",
        "List or update organization members. Use --dry-run to preview changes.",
    ),
    (
        "team",
        "ls <org>[:team] | create|destroy <org:team> | add|rm <org:team> <user>",
        "List or update teams and members. Writes require an explicit registry.",
    ),
    (
        "token",
        "list\n  mod token revoke <id...> --registry url [--dry-run]\n  mod token create --name <name> --registry <https-url>",
        "List redacted metadata, revoke by public ID or create a token with an interactive password prompt.",
    ),
    (
        "deprecate",
        "<package-spec> <message>",
        "Set a package deprecation notice in the registry.",
    ),
    (
        "undeprecate",
        "<package-spec>",
        "Remove a package deprecation notice from the registry.",
    ),
    (
        "dist-tag",
        "ls [package]\n  mod dist-tag add <package>@<version> [tag]\n  mod dist-tag rm <package> <tag>",
        "List or change registry distribution tags.",
    ),
    (
        "owner",
        "ls [package] | add|rm <user> [package]",
        "List owners or change ownership with an explicit registry. Use --dry-run to preview.",
    ),
    (
        "profile",
        "get [key...] [--json | --parseable]\n  mod profile set <key> <value> --registry url",
        "Read a profile or update email, fullname, homepage or github. Use set password with --registry over HTTPS in a terminal. Two-factor changes are unavailable.",
    ),
    (
        "whoami",
        "[--registry url]",
        "Show the active registry identity.",
    ),
    (
        "ping",
        "[--registry url] [--json]",
        "Check registry connectivity.",
    ),
    (
        "config",
        "get [key...]\n  mod config list [--json]\n  mod config set <key=value...> [--location project]\n  mod config delete <key...>",
        "Read and update configuration.",
    ),
    ("get", "[key...]", "Read configuration values."),
    (
        "set",
        "<key=value...> [--location project]",
        "Write configuration values.",
    ),
    (
        "fund",
        "[package] [--json]",
        "Inspect package funding links.",
    ),
    (
        "docs",
        "[package...] [--json]",
        "Print package documentation links.",
    ),
    (
        "bugs",
        "[package...] [--json]",
        "Print package issue tracker links.",
    ),
    (
        "repo",
        "[package...] [--json]",
        "Print package repository links.",
    ),
    (
        "explore",
        "<package> [-- <command>]",
        "Open a shell or run a shell command inside a local installed package.",
    ),
    (
        "help-search",
        "<text...> [--long]",
        "Search built-in command descriptions and options.",
    ),
    (
        "cache",
        "verify | ls [spec...] | add <spec...> [--cache path] [--json]",
        "List or add registry entries, or verify cached content and remove corrupt data.",
    ),
    ("prefix", "[-g]", "Print the local or global prefix."),
    (
        "root",
        "[-g]",
        "Print the local or global node_modules path.",
    ),
    (
        "sbom",
        "--sbom-format <cyclonedx|spdx> [--package-lock-only] [--omit type] [--sbom-type type]",
        "Generate a JSON software bill of materials from the dependency tree.",
    ),
    (
        "help",
        "[command]",
        "Show usage for an implemented command.",
    ),
];

pub fn subcommand_usage(name: &str, action: &str) -> Result<(), String> {
    let text = reference::subcommand_usage(name, action)?;
    println!("{text}");
    println!("\nnpm reference options are shown above. Native support is partial.");
    Ok(())
}

pub(super) fn usage_error(name: &str, prefix: &str) -> String {
    match reference::render(name, None, true) {
        Ok(Some(text)) if prefix.is_empty() => format!("EUSAGE: {text}"),
        Ok(Some(text)) => format!("EUSAGE: {prefix}\n\n{text}"),
        Ok(None) => format!("EUSAGE: Missing command reference for {name}"),
        Err(error) => error,
    }
}

/// --usage always renders the pinned command definition in the terminal.
/// The shorter native help and installed manuals remain available via help.
pub fn command_usage(name: &str) -> Result<(), String> {
    let text = reference::render(name, None, true)?
        .ok_or_else(|| format!("Missing command reference for {name}"))?;
    println!("{text}");
    println!("\nnpm reference options are shown above. Native support is partial.");
    if let Some((_, syntax, description)) = COMMANDS.iter().find(|row| row.0 == name) {
        let mut command = modpkg_cli::base_cmd::Command::new(name, description);
        command.syntax = syntax;
        println!("\n{description}\nUsage: {}", command.synopsis("mod"));
    }
    Ok(())
}

// npm/cli lib/utils/error-message.js handles EUNKNOWNCOMMAND on stdout.
// Suggest local scripts and executables without running them or editing the manifest.
pub fn unknown_command(name: &str, json: bool) {
    let pkg = super::prefix::local_prefix()
        .and_then(|root| modpkg_package_json::PackageJson::load(&root))
        .and_then(|mut pkg| {
            pkg.normalize_steps(&["scripts", "bin"], None)?;
            for field in ["scripts", "bin"] {
                let entries = pkg.content.get_mut(field);
                if let Some(names) = entries.and_then(serde_json::Value::as_object_mut) {
                    names.retain(|key, _| !key.contains(['/', '@', '=']));
                }
            }
            Ok(pkg.content)
        })
        .unwrap_or_default();
    let suggestions = super::run_script::did_you_mean::suggest(&pkg, name);
    println!(
        "Unknown command: \"{}\"",
        crate::utils::error_message::terminal(name)
    );
    println!("{}", crate::utils::error_message::redact(&suggestions));
    println!("To see a list of supported mod commands, run:\n  mod help");
    if json {
        let error = crate::utils::exit_handler::merge_error([], Some("EUNKNOWNCOMMAND"), "", "");
        println!("{}", serde_json::to_string_pretty(&error).unwrap());
    }
}

pub fn help(args: &[String]) -> Result<(), String> {
    let mut viewer = std::env::var("npm_config_viewer").ok();
    let mut long = std::env::var("npm_config_long").is_ok_and(|s| s == "true");
    let mut terms = vec![];
    let mut iter = args.iter().peekable();
    let mut section = None;
    while let Some(term) = iter.next() {
        match term.as_str() {
            "-l" | "--long" | "--no-long" => {
                let negated = term == "--no-long";
                let operand = iter.next_if(|s| matches!(s.as_str(), "true" | "false"));
                long = operand.is_none_or(|s| s == "true") != negated;
            }
            "--long=true" => long = true,
            "--long=false" => long = false,
            "--" => {
                terms.push(term.clone());
                terms.extend(iter.cloned());
                break;
            }
            "--viewer" => {
                let value = iter.next().ok_or("EUSAGE: missing viewer")?;
                viewer = Some(value.clone());
            }
            s if s.starts_with("--viewer=") => {
                viewer = Some(s["--viewer=".len()..].to_owned());
            }
            s if terms.is_empty()
                && section.is_none()
                && !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_digit()) =>
            {
                section = Some(s.parse::<u8>().unwrap_or(u8::MAX))
            }
            _ => terms.push(term.clone()),
        }
    }
    let viewer = usage::viewer(viewer.as_deref(), cfg!(windows));
    if !terms.is_empty() {
        return topic(&terms, section, viewer, long);
    }
    let columns = std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    println!("{}", usage::render(viewer, long, columns));
    Ok(())
}

fn topic(terms: &[String], section: Option<u8>, viewer: &str, long: bool) -> Result<(), String> {
    match terms {
        [name] => {
            let key = crate::utils::cmd_list::deref(name).unwrap_or(name);
            let key = if key == "homepage" { "docs" } else { key };
            if manual::show(key, section, viewer)? {
                return Ok(());
            }
            if name == "npm" && section == Some(7) {
                let mut names: Vec<_> = COMMANDS.iter().map(|item| item.0).collect();
                names.sort_unstable();
                let columns = std::env::var("COLUMNS")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                let text = usage::reference(
                    &names,
                    viewer,
                    columns,
                    "~/.npmrc",
                    super::script_env::NPM_VERSION,
                    "https://github.com/npm/cli",
                );
                println!("{text}");
                return Ok(());
            }
            if matches!(name.as_str(), "npm" | "npx") && section.is_none_or(|n| n == 1) {
                println!("{}", reference::launcher(name)?);
                return Ok(());
            }
            if key == "shorthands" && section.is_none_or(|n| n == 7) {
                println!("{}", modpkg_cli::npx::shorthands());
                return Ok(());
            }
            if key == "config" && section == Some(7) {
                print!("{}", modpkg_config::definition::markdown()?);
                return Ok(());
            }
            // Distinguish npm-config (the command) from config (all settings).
            let explicit = key.strip_prefix("npm-");
            let key = explicit.unwrap_or(key);
            let matcher = manual::matcher(key);
            let Some((cmd, usage, description)) = COMMANDS
                .iter()
                .filter(|(cmd, _, _)| {
                    section.is_none_or(|n| n == 1 || n == 7)
                        && (*cmd == key || matcher.as_ref().is_some_and(|m| m.is_match(cmd)))
                })
                .min_by_key(|row| row.0)
            else {
                if let Some(text) = manual::config_topic(key, section) {
                    println!("{text}");
                    return Ok(());
                }
                return search_topics(terms, long);
            };
            let key = *cmd;
            if let Some(text) = reference::render(key, section, explicit.is_some())? {
                println!("{text}");
                return Ok(());
            }
            if section == Some(7) {
                return search_topics(terms, long);
            }
            let mut command = modpkg_cli::base_cmd::Command::new(cmd, description);
            command.syntax = usage;
            println!("{description}\n\nUsage\n  {}", command.synopsis("mod"));
            if matches!(
                key,
                "run"
                    | "test"
                    | "start"
                    | "stop"
                    | "restart"
                    | "pkg"
                    | "exec"
                    | "pack"
                    | "publish"
                    | "diff"
                    | "sbom"
            ) {
                println!(
                    "\nWorkspace options\n  -w, --workspace <name-or-path> (repeatable)\n  --workspaces\n  --include-workspace-root"
                );
            }
        }
        _ => return search_topics(terms, long),
    }
    Ok(())
}

/// npm/cli lib/commands/help-search.js, searching the embedded local topics.
pub fn help_search(args: &[String]) -> Result<(), String> {
    search_topics(args, false)
}

fn search_topics(args: &[String], long: bool) -> Result<(), String> {
    use std::cmp::Reverse;
    let search = search::Options::parse(args)?;
    let terms = search.terms.as_slice();
    let long = long || search.long;
    let mut results = vec![];
    for &(name, usage, description) in COMMANDS {
        let content = format!("mod {name} {usage}\n{description}");
        let lower = content.to_lowercase();
        let mut hits = std::collections::BTreeMap::new();
        for term in terms {
            let n = lower.matches(&term.to_lowercase()).count();
            if n > 0 {
                hits.insert(term, n);
            }
        }
        if !hits.is_empty() {
            let rank = (
                Reverse(hits.len()),
                Reverse(hits.values().sum::<usize>()),
                Reverse(content.lines().count()),
                name,
            );
            let counts = hits
                .iter()
                .map(|(word, n)| format!("{word}:{n}"))
                .collect::<Vec<_>>()
                .join(" ");
            results.push((rank, name, counts, content));
        }
    }
    if results.is_empty() {
        println!("No matches in help for: {}\n", terms.join(" "));
        return Ok(());
    }
    results.sort_by_key(|r| r.0);
    if !long {
        println!(
            "Top hits for {}\n{}",
            terms
                .iter()
                .map(|s| format!("{s:?}"))
                .collect::<Vec<_>>()
                .join(" "),
            "—".repeat(80)
        );
    }
    for (index, (_, name, counts, content)) in results.iter().take(10).enumerate() {
        let cmd = format!("mod help {name}");
        let spaces = 80usize.saturating_sub(cmd.len() + counts.len()).max(1);
        if long && index > 0 {
            println!()
        }
        println!("{cmd}{}{counts}", " ".repeat(spaces));
        if long {
            println!("{}\n{}", "-".repeat(80), search.highlight(content))
        }
    }
    if !long {
        println!(
            "{}\n(run with -l or --long to see more context)",
            "—".repeat(80)
        )
    }
    Ok(())
}
