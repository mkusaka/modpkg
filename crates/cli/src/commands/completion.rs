//! Shell protocol and local candidates from npm/cli lib/commands/completion.js.
mod installed;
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

// npm parses global options before looking up the command. Use that shape
// for purely local command lists. Other providers (notably installed names)
// still need their original prefix, depth and global options.
fn static_words(previous: &[String]) -> Option<Vec<String>> {
    let (program, tail) = previous.split_first()?;
    let mut words = vec![program.clone()];
    let mut args = tail.iter().peekable();
    while let Some(arg) = args.next() {
        if arg.starts_with('-') {
            if modpkg_cli::npx::string_flag(arg) {
                args.next_if(|word| !word.starts_with('-') || *word == "-");
            } else if modpkg_cli::npx::completion_takes_value(arg) {
                args.next()?;
            } else {
                args.next_if(|word| modpkg_cli::npx::boolean_operand(arg, word));
            }
            continue;
        }
        if words.len() == 1 {
            let cmd = crate::utils::cmd_list::deref(arg)?;
            // Config.completion checks the original action spelling.
            if matches!(cmd, "config" | "get" | "set") && cmd != arg {
                return None;
            }
            if !matches!(
                cmd,
                "stage"
                    | "config"
                    | "get"
                    | "set"
                    | "run"
                    | "help"
                    | "trust"
                    | "access"
                    | "team"
                    | "org"
                    | "profile"
                    | "token"
                    | "cache"
                    | "version"
                    | "install"
                    | "install-scripts"
                    | "dist-tag"
                    | "audit"
                    | "patch"
            ) {
                return None;
            }
            words.push(cmd.to_owned());
        } else {
            words.push(arg.clone());
        }
    }
    Some(words)
}

// npm's shell dispatcher catches rejected subcommands and offers no words.
// Preserve diagnostics for direct callers querying a provider by index only.
fn unknown_action(message: String) -> Result<(), String> {
    if env::var_os("COMP_LINE").is_some() && env::var_os("COMP_POINT").is_some() {
        return Ok(());
    }
    Err(message)
}

pub fn completion(args: &[String]) -> Result<(), String> {
    let Some(index) = env::var("COMP_CWORD")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    else {
        return dump_script();
    };
    let words = if args.first().is_some_and(|s| s == "--") {
        &args[1..]
    } else {
        args
    };
    let Some(previous) = words.get(..index) else {
        return Ok(());
    };
    let previous = previous.iter().map(|s| unescape(s)).collect::<Vec<_>>();
    let word = words.get(index).map(String::as_str).unwrap_or_default();
    let partial = partial_word(word);
    let prefix = partial.as_str();
    let shell = env::var_os("COMP_LINE").is_some() && env::var_os("COMP_POINT").is_some();
    if let Some(stop) = previous.iter().position(|s| s == "--") {
        // npm still calls the install provider after the option terminator.
        // Later operands must not select a different command or option.
        let command = static_words(&previous[..stop]);
        if shell
            && command.as_ref().and_then(|v| v.get(1)).map(String::as_str) == Some("install")
            && let Some(folder) = install_folder(prefix)
            && folder.starts_with(prefix)
            && safe_candidate(&folder)
        {
            println!("{folder}");
        }
        return Ok(());
    }
    let positionals = static_words(&previous);
    if positionals.is_some()
        && env::var_os("COMP_LINE").is_some()
        && !prefix.starts_with('-')
        && previous.last().is_some_and(|word| word.starts_with('-'))
    {
        // npm does not complete values after a global option.
        return Ok(());
    }
    let previous = positionals.as_deref().unwrap_or(&previous);
    let index = previous.len();
    if index == 2
        && previous[1] == "completion"
        && let Some(home) = env::var_os("HOME")
    {
        for file in [".zshrc", ".bashrc"] {
            let item = format!(">>,~/{file}");
            if item.starts_with(prefix) && std::path::Path::new(&home).join(file).is_file() {
                println!("{item}");
            }
        }
        return Ok(());
    }
    if index >= 2 && previous[1] == "stage" {
        if index == 2 {
            for action in ["publish", "list", "view", "approve", "reject", "download"] {
                if action.starts_with(prefix) {
                    println!("{action}");
                }
            }
        }
        return Ok(());
    }
    if index >= 2 && previous[1] == "trust" {
        trust(previous, prefix);
        return Ok(());
    }
    if index >= 2 && previous[1] == "unpublish" && !prefix.starts_with('-') {
        for name in super::unpublish::completion(index - 2, prefix)? {
            if safe_candidate(&name) {
                println!("{name}");
            }
        }
        return Ok(());
    }
    if index >= 2 && previous[1] == "deprecate" && !prefix.starts_with('-') {
        if index == 2 {
            for name in super::deprecate::completion(prefix)? {
                if safe_candidate(&name) {
                    println!("{name}");
                }
            }
        }
        return Ok(());
    }
    let mut candidates = BTreeSet::new();
    let mut filter = prefix;
    if prefix.starts_with('-') {
        // The full shell protocol completes command-specific definitions only.
        // Direct callers using just COMP_CWORD retain the mod flag shortcuts.
        if env::var_os("COMP_LINE").is_some() {
            return Ok(());
        }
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
        let matches: Vec<_> = crate::utils::cmd_list::NAMES
            .iter()
            .copied()
            .filter(|(name, _)| name.starts_with(prefix))
            .collect();
        if let Some((_, canonical)) = matches.first()
            && matches.iter().all(|(_, name)| name == canonical)
        {
            if canonical.starts_with(prefix) {
                println!("{canonical}");
            }
        } else {
            for (name, _) in matches {
                println!("{name}");
            }
        }
        return Ok(());
    } else if index >= 2 && matches!(previous[1].as_str(), "config" | "get" | "set") {
        let command = previous[1].as_str();
        if command == "config" && index == 2 {
            for key in ["get", "set", "delete", "ls", "rm", "edit", "fix", "list"] {
                if key.starts_with(prefix) && !(prefix == "l" && key == "list") {
                    println!("{key}");
                }
            }
        } else {
            let action = if command == "config" { 2 } else { 1 };
            if matches!(previous[action].as_str(), "get" | "delete" | "rm")
                || previous[action] == "set" && index == action + 1
            {
                // Object.keys(definitions) follows declaration order. Never
                // complete from the user's actual config or credential keys.
                for (definition, _) in modpkg_config::definition::reference()? {
                    if definition.key.starts_with(prefix) {
                        println!("{}", definition.key);
                    }
                }
            }
        }
        return Ok(());
    } else if index >= 2 && previous.get(1).is_some_and(|s| s == "install-scripts") {
        let modes = ["approve", "deny", "ls", "prune"];
        if let Some(mode) = previous.get(2) {
            if !modes.contains(&mode.as_str()) {
                return unknown_action(format!("{} not recognized", mode.escape_default()));
            }
        } else {
            candidates.extend(modes.map(String::from));
        }
    } else if previous.get(1).is_some_and(|s| s == "help") {
        if index == 2 {
            for topic in super::help::completion()
                .into_iter()
                .filter(|name| name.starts_with(prefix))
            {
                println!("{topic}")
            }
        }
        return Ok(());
    } else if index >= 3
        && previous
            .get(1)
            .and_then(|s| crate::utils::cmd_list::deref(s))
            == Some("view")
    {
        if let Some(fields) = super::view::completion(&previous[2]) {
            candidates.extend(fields);
        }
    } else if index >= 2
        && previous
            .get(1)
            .is_some_and(|s| matches!(s.as_str(), "access" | "team" | "org" | "token"))
    {
        let options: &[&str] = match previous {
            [_, command] if command == "token" => &["list", "revoke", "create"],
            [_, command, sub, ..] if command == "token" => match sub.as_str() {
                "list" | "revoke" | "create" => &[],
                _ => return unknown_action(super::token::unknown(sub, "not recognized")),
            },
            [_, command] if command == "org" => &["set", "rm", "ls"],
            [_, command, sub] if command == "org" => match sub.as_str() {
                "add" | "set" | "rm" | "ls" => &[],
                _ => return unknown_action(format!("{} not recognized", sub.escape_default())),
            },
            [_, command] if command == "team" => &["create", "destroy", "add", "rm", "ls"],
            [_, command, sub] if command == "team" => match sub.as_str() {
                "create" | "destroy" | "add" | "rm" | "ls" => &[],
                _ => return unknown_action(format!("{} not recognized", sub.escape_default())),
            },
            [_, _] => &["get", "grant", "list", "revoke", "set"],
            [_, _, sub] => match sub.as_str() {
                "list" | "ls" => &["packages", "collaborators"],
                "get" => &["status"],
                "set" => &[
                    "status=public",
                    "status=private",
                    "mfa=none",
                    "mfa=publish",
                    "mfa=automation",
                    "2fa=none",
                    "2fa=publish",
                    "2fa=automation",
                ],
                "grant" => &["read-only", "read-write"],
                "revoke" => &[],
                _ => return unknown_action(format!("{} not recognized", sub.escape_default())),
            },
            _ => &[],
        };
        for word in options.iter().filter(|s| s.starts_with(prefix)) {
            println!("{word}");
        }
        return Ok(());
    } else if index >= 2 && previous.get(1).is_some_and(|s| s == "owner") {
        let options = match previous {
            [_, _] => vec!["add".into(), "rm".into(), "ls".into()],
            [_, _, arg] if arg == "rm" => super::owner::completion().unwrap_or_default(),
            _ => vec![],
        };
        for name in options {
            if name.starts_with(prefix) && safe_candidate(&name) {
                println!("{name}");
            }
        }
        return Ok(());
    } else if index >= 2 && previous.get(1).is_some_and(|s| s == "profile") {
        let options: &[&str] = match previous.get(2).map(String::as_str) {
            None => &["enable-2fa", "disable-2fa", "get", "set"],
            Some("enable-2fa" | "enable-tfa") => &["auth-and-writes", "auth-only"],
            Some("disable-2fa" | "disable-tfa" | "get" | "set") => &[],
            Some(other) => {
                return unknown_action(format!("{} not recognized", other.escape_default()));
            }
        };
        for word in options.iter().filter(|s| s.starts_with(prefix)) {
            println!("{word}");
        }
        return Ok(());
    } else if index >= 3 && previous.get(1).is_some_and(|s| s == "audit") {
        if !matches!(previous[2].as_str(), "fix" | "signatures") {
            return unknown_action(format!(
                "EUSAGE: {} not recognized",
                previous[2].escape_default()
            ));
        }
    } else if index >= 2 && previous[1] == "install" {
        // npm accepts multiple packages. Only the current word selects a folder.
        if let Some(package) = install_folder(prefix) {
            // npm's shell wrapper filters the provider's normalized path.
            if !shell {
                filter = "";
            }
            candidates.insert(package);
        }
    } else if index >= 2 && installed::complete(previous, prefix)? {
        return Ok(());
    } else if index == 2 {
        let cmd = previous
            .get(1)
            .and_then(|s| crate::utils::cmd_list::deref(s));
        if cmd == Some("link") {
            candidates.extend(super::link::completion()?);
        }
        if cmd == Some("dist-tag") {
            for word in ["add", "rm", "ls"] {
                if word.starts_with(prefix) {
                    println!("{word}");
                }
            }
            return Ok(());
        }
        if cmd == Some("patch") {
            for word in ["add", "commit", "update", "ls", "rm"] {
                if word.starts_with(prefix) {
                    println!("{word}");
                }
            }
            return Ok(());
        }
        if cmd == Some("audit") {
            candidates.extend(["fix", "signatures"].map(String::from));
        }
        if cmd == Some("cache") {
            for name in ["add", "clean", "verify", "ls", "npx"] {
                if name.starts_with(prefix) {
                    println!("{name}");
                }
            }
            return Ok(());
        }
        if cmd == Some("version") {
            for name in [
                "major",
                "minor",
                "patch",
                "premajor",
                "preminor",
                "prepatch",
                "prerelease",
                "from-git",
            ] {
                if name.starts_with(prefix) {
                    println!("{name}");
                }
            }
            return Ok(());
        }
        if cmd == Some("run") {
            // Object.keys lists array indices first. Fish adds a short description.
            let fish = env::var("COMP_FISH").is_ok_and(|v| v == "true");
            if let Ok(mut pkg) = PackageJson::load(&super::prefix::local_prefix()?)
                && pkg.normalize().is_ok()
                && let Some(scripts) = pkg
                    .content
                    .get_mut("scripts")
                    .and_then(serde_json::Value::as_object_mut)
            {
                super::pkg::order_properties(scripts);
                for (name, script) in scripts {
                    if !name.starts_with(prefix) || !safe_candidate(name) {
                        continue;
                    }
                    if fish {
                        // npm slices 30 UTF-16 units. A split surrogate is
                        // replaced when Node writes the result as UTF-8.
                        let text = script.as_str().unwrap_or_default();
                        let detail: String = js_prefix(text, 30)
                            .map(|ch| if ch.is_control() { ' ' } else { ch })
                            .collect();
                        println!("{name}\t{detail}");
                    } else {
                        println!("{name}");
                    }
                }
            }
            return Ok(());
        }
        let subcommands: &[&str] = match cmd {
            Some("pkg") => &["get", "set", "delete", "fix"],
            _ => &[],
        };
        candidates.extend(subcommands.iter().map(|s| s.to_string()));
    }
    for candidate in candidates {
        if candidate.starts_with(filter) && safe_candidate(&candidate) {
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

fn safe_candidate(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_@./:".contains(&b))
}

fn dump_script() -> Result<(), String> {
    use std::io::{self, Write};
    if crate::utils::is_windows::is_windows_shell(
        cfg!(windows),
        env::var("MSYSTEM").ok().as_deref(),
        env::var("TERM").ok().as_deref(),
    ) {
        return Err("ENOTSUP: mod completion supported only in MINGW / Git bash on Windows".into());
    }
    // Process substitution can close the pipe after consuming the script.
    match writeln!(io::stdout().lock(), "{BASH}") {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn unescape(word: &str) -> String {
    if let Some(rest) = word.strip_prefix('\'') {
        rest.strip_suffix('\'').unwrap_or(rest).to_owned()
    } else {
        word.replace("\\ ", " ")
    }
}

fn js_prefix(text: &str, units: usize) -> impl Iterator<Item = char> + '_ {
    char::decode_utf16(text.encode_utf16().take(units))
        .map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER))
}

fn partial_word(word: &str) -> String {
    let Some((line, point)) = env::var("COMP_LINE").ok().zip(
        env::var("COMP_POINT")
            .ok()
            .and_then(|p| p.parse::<usize>().ok()),
    ) else {
        return unescape(word);
    };
    // npm takes line.slice(0, COMP_POINT) before inspecting the current
    // word. Keep ordinary ASCII and end-of-line requests allocation-free.
    let prefix: String;
    let before = if point >= line.len() {
        line.as_str()
    } else if line.is_ascii() {
        &line[..point]
    } else {
        prefix = js_prefix(&line, point).collect();
        prefix.as_str()
    };
    if before.ends_with(word) {
        return unescape(word);
    }
    let partial = before
        .rsplit_once(char::is_whitespace)
        .map_or(before, |(_, v)| v);
    if word.starts_with(partial) {
        unescape(partial)
    } else {
        unescape(word)
    }
}

fn trust(previous: &[String], prefix: &str) {
    let Some(provider) = previous.get(2) else {
        for name in ["github", "gitlab", "circleci", "list", "revoke"] {
            if name.starts_with(prefix) {
                println!("{name}");
            }
        }
        return;
    };
    if !prefix.starts_with('-') {
        return;
    }
    let mut names = match provider.as_str() {
        "github" => vec!["file", "repository", "repo", "environment", "env"],
        "gitlab" => vec!["file", "project", "environment", "env"],
        "circleci" => vec![
            "org-id",
            "project-id",
            "pipeline-definition-id",
            "vcs-origin",
            "context-id",
        ],
        "list" => vec!["json", "registry"],
        "revoke" => vec!["id", "dry-run", "registry"],
        _ => return,
    };
    let boolean = match provider.as_str() {
        "list" => vec!["json"],
        "revoke" => vec!["dry-run"],
        _ => {
            let publish = [
                "allow-publish",
                "allow-stage-publish",
                "allow-staged-publish",
            ];
            names.extend(publish);
            names.extend(["dry-run", "json", "registry", "yes"]);
            let mut flags = publish.to_vec();
            flags.extend(["dry-run", "json", "yes"]);
            flags
        }
    };
    let body = prefix.trim_start_matches('-');
    let dashes = &prefix[..prefix.len() - body.len()];
    let no = &body[..body.len() - body.trim_start_matches("no-").len()];
    let no = if no.is_empty() { "no-" } else { no };
    for name in names
        .into_iter()
        .map(|s| format!("{dashes}{s}"))
        .chain(boolean.into_iter().map(|s| format!("{dashes}{no}{s}")))
    {
        if name.starts_with(prefix) {
            println!("{name}");
        }
    }
}
