//! Executable-token handling from libnpmexec/lib/run-script.js. Explicit
//! --call scripts are passed to the selected shell without quoting.
use modpkg_run_script::RunOptions;
use std::path::Path;

fn default_shell(windows: bool, comspec: Option<&str>) -> &str {
    if windows {
        comspec.filter(|name| !name.is_empty()).unwrap_or("cmd")
    } else {
        "sh"
    }
}

pub(super) fn defaults(opts: &mut RunOptions) {
    if opts.script_shell.is_none() {
        let comspec = std::env::var("ComSpec").ok();
        opts.script_shell = Some(default_shell(cfg!(windows), comspec.as_deref()).into());
    }
    opts.env
        .entry("npm_command".into())
        .or_insert_with(|| "exec".into());
    opts.inherit = true;
}

fn cmd_token(token: &str) -> Result<String, String> {
    if token.contains(['"', '%', '!']) || token.chars().any(|c| c < ' ') {
        return Err(format!(
            "EINVALIDCOMMAND: Invalid executable name for cmd.exe: {token:?}"
        ));
    }
    let mut output = String::new();
    for ch in format!("\"{token}\"").chars() {
        if " ^&()<>|\";,*?=@".contains(ch) {
            output.push('^');
        }
        output.push(ch);
    }
    Ok(output)
}

fn powershell_word(token: &str) -> String {
    let mut result = String::from("'");
    for c in token.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            result.push(c);
        }
        result.push(c);
    }
    result.push('\'');
    result
}

fn invocation(
    shell: &str,
    name: &str,
    node: bool,
    args: &mut Vec<String>,
) -> Result<String, String> {
    let shell = shell
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(shell)
        .to_ascii_lowercase();
    let prefix = if node { "node " } else { "" };
    match shell.strip_suffix(".exe").unwrap_or(&shell) {
        "cmd" => Ok(format!("{prefix}{}", cmd_token(name)?)),
        "powershell" | "pwsh" => {
            // Encode the full invocation so run-script never applies POSIX
            // quoting to forwarded PowerShell argument tokens.
            let mut command = if node {
                String::from("& 'node' ")
            } else {
                String::from("& ")
            };
            command.push_str(&powershell_word(name));
            for arg in args.drain(..) {
                command.push(' ');
                command.push_str(&powershell_word(&arg));
            }
            Ok(command)
        }
        _ => Ok(format!("{prefix}'{}'", name.replace('\'', "'\\''"))),
    }
}

fn script_shell(shell: Option<&Path>) -> &str {
    shell
        .and_then(Path::to_str)
        .unwrap_or(if cfg!(windows) { "cmd" } else { "sh" })
}

pub(super) fn notice_line(
    opts: &RunOptions,
    name: &str,
    args: &[String],
) -> Result<String, String> {
    let mut args = args.to_vec();
    let shell = script_shell(opts.script_shell.as_deref());
    let script = invocation(shell, name, false, &mut args)?;
    Ok(format!("{script} {}", args.join(" ")).trim().to_owned())
}

pub(super) fn command(
    path: &Path,
    from_manifest: bool,
    opts: &mut RunOptions,
) -> Result<String, String> {
    let node = from_manifest
        && matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("js" | "cjs" | "mjs")
        );
    let name = path.to_str().ok_or("EINVALIDCOMMAND: invalid UTF-8 path")?;
    let shell = script_shell(opts.script_shell.as_deref());
    invocation(shell, name, node, &mut opts.args)
}

/// The interactive entry point is opt-in. Embedders decide where terminal
/// messages go and use their existing foreground runner for the shell.
pub fn interactive(
    opts: RunOptions,
    tty: bool,
    ci: bool,
    color: bool,
    output: impl FnMut(&str),
    run: impl FnOnce(&RunOptions) -> Result<i32, String>,
) -> Result<i32, String> {
    interactive_in_workspace(opts, None, tty, ci, color, output, run)
}

/// Use npm's workspace location message for an explicitly selected package.
pub fn interactive_in_workspace(
    mut opts: RunOptions,
    workspace: Option<&str>,
    tty: bool,
    ci: bool,
    color: bool,
    mut output: impl FnMut(&str),
    run: impl FnOnce(&RunOptions) -> Result<i32, String>,
) -> Result<i32, String> {
    defaults(&mut opts);
    if tty {
        if ci {
            output("warn exec Interactive mode disabled in CI environment");
            return Ok(0);
        }
        let path = opts.path.to_string_lossy().replace(char::is_control, " ");
        let location = workspace.map_or_else(String::new, |name| {
            let name = name.replace(char::is_control, " ");
            if color {
                format!("in workspace \x1b[32m{name}\x1b[39m")
            } else {
                format!("in workspace {name}")
            }
        });
        let prompt = if color {
            format!(
                "\x1b[0m\x1b[0m\n\x1b[0mEntering npm script environment\x1b[0m\x1b[0m{location} at location:\x1b[0m\n\x1b[0m\x1b[2m{path}\x1b[22m\x1b[0m\x1b[1m\x1b[22m\n\x1b[1mType 'exit' or ^D when finished\x1b[22m\n\x1b[1m\x1b[22m"
            )
        } else {
            format!(
                "\nEntering npm script environment{location} at location:\n{path}\nType 'exit' or ^D when finished\n"
            )
        };
        output(&prompt);
    }
    let shell = opts.script_shell.as_ref().unwrap().clone();
    // npm uses the default shell name verbatim as npm_lifecycle_script.
    // Keep quoting for custom executable paths with shell metacharacters.
    opts.cmd = Some(match shell.to_str() {
        Some(name @ ("sh" | "/bin/sh" | "/bin/bash" | "bash" | "cmd" | "cmd.exe")) => {
            name.to_owned()
        }
        _ => command(&shell, false, &mut opts)?,
    });
    opts.args.clear();
    run(&opts)
}

pub(super) fn call_script(script: &str, args: &[String], opts: &mut RunOptions) -> String {
    opts.args = args.to_vec();
    script.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_shell_defaults() {
        assert_eq!(default_shell(false, None), "sh");
        assert_eq!(default_shell(true, Some("CMD")), "CMD");
        assert_eq!(default_shell(true, Some("")), "cmd");
        assert_eq!(
            invocation(default_shell(true, None), "if", false, &mut vec![]).unwrap(),
            r#"^"if^""#
        );
    }

    #[test]
    fn posix_tokens() {
        let mut args = vec!["O'Brien".into()];
        assert_eq!(
            invocation("sh", "evil'; touch pwned #", false, &mut args).unwrap(),
            r#"'evil'\''; touch pwned #'"#
        );
        assert_eq!(
            invocation("bash", "bin$(echo injected)'name", false, &mut args).unwrap(),
            r#"'bin$(echo injected)'\''name'"#
        );
        assert_eq!(args, ["O'Brien"]);
    }

    #[test]
    fn cmd_executable_tokens() {
        for shell in ["cmd", "CMD.EXE", r"C:\Windows\System32\cmd.exe"] {
            let mut args = vec!["an argument".into(), "literal&argument".into()];
            assert_eq!(
                invocation(shell, "bin&echo injected", false, &mut args).unwrap(),
                r#"^"bin^&echo^ injected^""#
            );
            assert_eq!(args, ["an argument", "literal&argument"]);
        }
        for (name, expected) in [
            ("if", r#"^"if^""#),
            ("two words", r#"^"two^ words^""#),
            (
                r"C:\Program Files\bin.cmd",
                r#"^"C:\Program^ Files\bin.cmd^""#,
            ),
            ("bin'name", r#"^"bin'name^""#),
            ("bin(^);,=@", r#"^"bin^(^^^)^;^,^=^@^""#),
        ] {
            assert_eq!(cmd_token(name).unwrap(), expected);
        }
        for name in [
            "bin%PATH%",
            "bin!PATH!",
            "bin\" & echo injected",
            "bin\necho injected",
            "bin\recho injected",
            "bin\0name",
            "bin\tname",
        ] {
            assert!(cmd_token(name).unwrap_err().starts_with("EINVALIDCOMMAND"));
        }
    }

    #[test]
    fn powershell_commands() {
        for shell in [
            "powershell",
            "pwsh.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            "C:/Program Files/PowerShell/7/pwsh.exe",
        ] {
            let mut args = vec!["literal argument".into()];
            assert_eq!(
                invocation(shell, "bin'name; Write-Output injected", false, &mut args).unwrap(),
                "& 'bin''name; Write-Output injected' 'literal argument'"
            );
            assert!(args.is_empty());
        }
        for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
            let name = format!("bin{quote}; Write-Output unexpected; #");
            let pkg = serde_json::json!({"name":"test","bin":{(name.clone()):"bin.js"}});
            assert_eq!(modpkg_bin_links::bins(&pkg)[0].0, name);
            assert_eq!(
                invocation("pwsh", &name, false, &mut vec![]).unwrap(),
                format!("& 'bin{quote}{quote}; Write-Output unexpected; #'")
            );
        }
    }

    #[test]
    fn powershell_arguments() {
        let mut args = [
            "O'Brien",
            "left‘quote",
            "right’quote",
            "low‚quote",
            "reversed‛quote",
            "",
            "literal$argument; & ` \"",
            r"C:\trailing\",
        ]
        .map(String::from)
        .to_vec();
        let result = invocation("powershell.exe", "tool", false, &mut args).unwrap();
        assert_eq!(
            result,
            r#"& 'tool' 'O''Brien' 'left‘‘quote' 'right’’quote' 'low‚‚quote' 'reversed‛‛quote' '' 'literal$argument; & ` "' 'C:\trailing\'"#
        );
        assert!(args.is_empty());
    }
    #[test]
    fn interactive_output() {
        let mut messages = vec![];
        for color in [true, false] {
            let code = interactive(
                RunOptions::new(Path::new("/foo/"), "npx"),
                true,
                false,
                color,
                |message| messages.push(message.to_string()),
                |opts| {
                    assert!(opts.args.is_empty());
                    assert!(opts.inherit);
                    assert!(opts.cmd.is_some());
                    Ok(7)
                },
            )
            .unwrap();
            assert_eq!(code, 7);
        }
        let expected: Vec<String> =
            serde_json::from_str(include_str!("../tests/interactive.json")).unwrap();
        assert_eq!(messages, expected);
    }

    #[test]
    fn interactive_workspace_location() {
        for color in [false, true] {
            let mut output = String::new();
            interactive_in_workspace(
                RunOptions::new(Path::new("pkg"), "npx"),
                Some("app"),
                true,
                false,
                color,
                |message| output.push_str(message),
                |_| Ok(0),
            )
            .unwrap();
            let expected = if color {
                "in workspace \x1b[32mapp\x1b[39m at location:"
            } else {
                "environmentin workspace app at location:\npkg"
            };
            assert!(output.contains(expected), "{output:?}");
        }
    }
    #[test]
    fn tty_and_ci() {
        let mut opts = RunOptions::new(Path::new("/foo/"), "npx");
        opts.script_shell = Some("sh".into());
        assert_eq!(
            interactive(
                opts,
                false,
                false,
                false,
                |_| panic!(),
                |opts| {
                    assert!(opts.args.is_empty());
                    Ok(5)
                }
            )
            .unwrap(),
            5
        );
        let mut log = String::new();
        let code = interactive(
            RunOptions::new(Path::new("/foo/"), "npx"),
            true,
            true,
            false,
            |s| log = s.into(),
            |_| panic!(),
        )
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(log, "warn exec Interactive mode disabled in CI environment");
    }

    #[test]
    fn explicit_call() {
        for shell in ["sh", "cmd.exe", "powershell", "pwsh.exe"] {
            let mut opts = RunOptions::new(Path::new("."), "npx");
            opts.script_shell = Some(shell.into());
            let args = vec!["an argument".into(), "%literal%".into()];
            assert_eq!(
                call_script("echo first && echo second", &args, &mut opts),
                "echo first && echo second"
            );
            assert_eq!(opts.args, args);
        }
    }

    #[test]
    fn platform_shell_dispatch() {
        // Drive the Windows and POSIX branches with explicit shell values.
        // Keep the process runner mocked, including the no-argument case.
        for windows in [true, false] {
            let mut opts = RunOptions::new(Path::new("."), "npx");
            opts.script_shell = Some(default_shell(windows, None).into());
            let script = command(Path::new("test"), false, &mut opts).unwrap();
            assert_eq!(script, if windows { r#"^"test^""# } else { "'test'" });
            let mut warned = false;
            let result = interactive(
                opts,
                true,
                true,
                false,
                |s| {
                    warned = true;
                    assert_eq!(s, "warn exec Interactive mode disabled in CI environment");
                },
                |_| panic!("interactive shell must not start in CI"),
            )
            .unwrap();
            assert_eq!(result, 0);
            assert!(warned);
        }
    }

    #[test]
    fn no_arguments() {
        let status = interactive(
            RunOptions::new(Path::new("."), "npx"),
            false,
            false,
            false,
            |_| panic!("unexpected banner"),
            |opts| {
                assert!(opts.args.is_empty());
                assert_eq!(opts.event, "npx");
                assert_eq!(opts.env["npm_command"], "exec");
                Ok(3)
            },
        )
        .unwrap();
        assert_eq!(status, 3);
    }
}
