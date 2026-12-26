//! Terminal help for the implemented portion of npm/cli lib/commands/help.js.
//! No network access, external documentation readers or project scripts.
const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "install",
        "[package...] [--save-dev] [--save-exact] [--package-lock-only] [--offline] [--ignore-scripts]",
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
        "[package...] [--all] [--depth n] [--package-lock-only] [--json]",
        "Inspect the local dependency tree.",
    ),
    (
        "explain",
        "<package-or-path> [--json]",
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
        "[--audit-level level] [--json]",
        "Send package names and versions to the audit registry for advisory reporting. Automatic fixes are unavailable.",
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
        "[--package=name] -- <command> [args...]\n  mod exec -c <script>",
        "Run an installed local executable or a shell command. No automatic package downloads.",
    ),
    (
        "init",
        "--yes",
        "Create a local package manifest using defaults.",
    ),
    (
        "pkg",
        "get [field...] [--json]\n  mod pkg set <key=value...> [--json] [--force]\n  mod pkg delete <field...>\n  mod pkg fix",
        "Inspect, edit or normalize package.json.",
    ),
    (
        "pack",
        "[directory...] [--dry-run] [--pack-destination path] [--ignore-scripts] [--json]",
        "Pack local directories without bundled dependencies. Dry runs can still execute lifecycle scripts.",
    ),
    (
        "version",
        "[version|major|minor|patch|premajor|preminor|prepatch|prerelease|from-git] [--preid id] [--ignore-scripts] [--git-tag-version]",
        "Show versions or update the local package and lockfile. Git commits and tags require an explicit --git-tag-version.",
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
        "dist-tag",
        "ls [package]",
        "List registry distribution tags.",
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
    ("config", "get <key...>", "Read configuration values."),
    (
        "cache",
        "verify [--cache path] [--json]",
        "Verify cached content and remove corrupted data.",
    ),
    ("prefix", "", "Print the local project prefix."),
    ("root", "", "Print the local node_modules path."),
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

fn canonical(name: &str) -> &str {
    match name {
        "i" | "add" => "install",
        "up" => "update",
        "remove" | "rm" => "uninstall",
        "list" => "ls",
        "why" => "explain",
        "info" | "show" | "v" => "view",
        "run-script" => "run",
        "x" => "exec",
        "it" => "install-test",
        "sit" | "cit" | "clean-install-test" => "install-ci-test",
        "ddp" => "dedupe",
        "rb" => "rebuild",
        "get" => "config",
        other => other,
    }
}

pub fn help(args: &[String]) -> Result<(), String> {
    match args {
        [] => {
            println!(
                "mod {} — experimental npm-compatible package manager",
                env!("CARGO_PKG_VERSION")
            );
            println!("\nUsage\n  mod <command> [options]\n  mod help <command>\n  mod --version");
            println!(
                "\nCommon commands\n  mod install [package...]\n  mod ci [--offline]\n  mod run <script> [-- args...]\n  mod pkg get [field...] [--json]"
            );
            println!("\nCommands");
            for row in COMMANDS.chunks(5) {
                let text = row
                    .iter()
                    .map(|(name, _, _)| format!("{name:<17}"))
                    .collect::<String>();
                println!("  {}", text.trim_end());
            }
            println!("\nCompatibility is partial. Check command help for supported options.");
        }
        [name] => {
            let key = canonical(name);
            let Some((cmd, usage, description)) = COMMANDS.iter().find(|(cmd, _, _)| *cmd == key)
            else {
                return Err(format!("No help available for {}", name.escape_default()));
            };
            println!(
                "{description}\n\nUsage\n  mod {}",
                format!("{cmd} {usage}").trim_end()
            );
            if matches!(
                key,
                "run" | "test" | "start" | "stop" | "restart" | "pkg" | "exec" | "pack" | "sbom"
            ) {
                println!(
                    "\nWorkspace options\n  -w, --workspace <name-or-path> (repeatable)\n  --workspaces\n  --include-workspace-root"
                );
            }
        }
        _ => return Err("EUSAGE: mod help [command]".into()),
    }
    Ok(())
}
