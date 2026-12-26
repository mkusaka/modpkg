//! Shell protocol and local candidates from npm/cli lib/commands/completion.js.
use modpkg_package_json::PackageJson;
use std::{collections::BTreeSet, env};

const BASH: &str = r#"_mod_complete() {
    local line
    COMPREPLY=()
    while IFS= read -r line; do
        COMPREPLY+=("$line")
    done < <(COMP_CWORD="$COMP_CWORD" COMP_LINE="$COMP_LINE" COMP_POINT="$COMP_POINT" command mod completion -- "${COMP_WORDS[@]}")
}
complete -o default -F _mod_complete mod"#;

pub fn completion(args: &[String]) -> Result<(), String> {
    let Some(index) = env::var("COMP_CWORD")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    else {
        println!("{BASH}");
        return Ok(());
    };
    let words = if args.first().is_some_and(|s| s == "--") {
        &args[1..]
    } else {
        args
    };
    let Some(previous) = words.get(..index) else {
        return Ok(());
    };
    let prefix = words.get(index).map(String::as_str).unwrap_or_default();
    let mut candidates = BTreeSet::new();
    if prefix.starts_with('-') {
        candidates.extend(
            [
                "--offline",
                "--registry",
                "--cache",
                "--ignore-scripts",
                "--workspace",
                "--workspaces",
                "--json",
                "--help",
                "--dry-run",
            ]
            .map(String::from),
        );
    } else if index == 1 {
        candidates.extend(super::help::COMMANDS.iter().map(|e| e.0.to_owned()));
    } else if index == 2 {
        let cmd = previous
            .get(1)
            .and_then(|s| crate::utils::cmd_list::deref(s));
        let fields: &[&str] = match cmd {
            Some("run") => &["scripts"],
            Some("uninstall" | "update" | "explain" | "ls") => &[
                "dependencies",
                "devDependencies",
                "optionalDependencies",
                "peerDependencies",
            ],
            _ => &[],
        };
        if !fields.is_empty()
            && let Ok(pkg) = PackageJson::load(&super::prefix::local_prefix()?)
        {
            for key in fields {
                if let Some(map) = pkg.content[*key].as_object() {
                    candidates.extend(map.keys().cloned());
                }
            }
        }
        let subcommands: &[&str] = match cmd {
            Some("pkg") => &["get", "set", "delete", "fix"],
            Some("config") => &["get", "set", "delete", "list"],
            Some("dist-tag") => &["ls", "add", "rm"],
            _ => &[],
        };
        candidates.extend(subcommands.iter().map(|s| s.to_string()));
    }
    for candidate in candidates {
        if candidate.starts_with(prefix)
            && candidate
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_@./:".contains(&b))
        {
            println!("{candidate}");
        }
    }
    Ok(())
}
