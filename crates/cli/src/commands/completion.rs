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
    let mut filter = prefix;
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
        if cmd == Some("install")
            && let Some(package) = install_folder(prefix)
        {
            // Node's path.join drops a leading "./".
            filter = "";
            candidates.insert(package);
        }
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
        if candidate.starts_with(filter)
            && candidate
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_@./:".contains(&b))
        {
            println!("{candidate}");
        }
    }
    Ok(())
}

// npm/cli lib/commands/install.js: leave ambiguous partials to the shell.
fn install_folder(word: &str) -> Option<String> {
    if word.starts_with("http://") || word.starts_with("https://") || word == "/" {
        return None;
    }
    let (parent, partial) = word.rsplit_once('/')?;
    let path = std::path::Path::new(if parent.is_empty() { "/" } else { parent });
    let mut matches = std::fs::read_dir(path).ok()?.flatten().filter(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|s| s.starts_with(partial))
            && entry.path().join("package.json").is_file()
    });
    let package = matches.next()?.path();
    if matches.next().is_some() {
        return None;
    }
    Some(
        package
            .strip_prefix(".")
            .unwrap_or(&package)
            .to_str()?
            .replace('\\', "/"),
    )
}
