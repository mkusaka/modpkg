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
    let shell = opts
        .script_shell
        .as_deref()
        .and_then(Path::to_str)
        .unwrap_or(if cfg!(windows) { "cmd" } else { "sh" });
    let name = path.to_str().ok_or("EINVALIDCOMMAND: invalid UTF-8 path")?;
    invocation(shell, name, node, &mut opts.args)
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
}
