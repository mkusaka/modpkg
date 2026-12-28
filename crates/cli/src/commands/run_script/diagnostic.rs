//! Diagnostic rendering only, following @npmcli/promise-spawn/lib/{index,escape}.js.
//! These strings are never used to launch a process.
pub(super) fn render(shell: &str, script: &str, args: &[String]) -> String {
    let name = shell.rsplit('\\').next().unwrap_or_default();
    let cmd = name.eq_ignore_ascii_case("cmd") || name.eq_ignore_ascii_case("cmd.exe");
    let switches = if cmd { "/d /s /c" } else { "-c" };
    let mut display = format!("{shell} {switches} {script}");
    let batch = cmd && explicit_batch(script);
    for arg in args {
        display.push(' ');
        if cmd {
            display.push_str(&cmd_arg(arg, batch));
        } else {
            display.push_str(&sh_arg(arg));
        }
    }
    display
}

// Decode only the first command token. A failed command can already have
// changed PATH entries or removed the executable, so do not look it up again.
fn explicit_batch(script: &str) -> bool {
    let mut token = String::new();
    let mut quoted = false;
    let mut chars = script.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' if !quoted => break,
            '^' if !quoted => token.push(chars.next().unwrap_or('^')),
            '"' => {
                quoted = !quoted;
                token.push(ch);
            }
            _ => token.push(ch),
        }
    }
    let token = token
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(&token);
    token
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

fn cmd_arg(input: &str, batch: bool) -> String {
    if input.is_empty() {
        return "\"\"".into();
    }
    let mut arg = String::new();
    if input.contains([' ', '\t', '\n', '\x0b', '"']) {
        arg.push('"');
        let mut slashes = 0;
        for ch in input.chars() {
            if ch == '\\' {
                slashes += 1;
                continue;
            }
            let count = if ch == '"' { 2 * slashes + 1 } else { slashes };
            arg.extend(std::iter::repeat_n('\\', count));
            arg.push(ch);
            slashes = 0;
        }
        arg.extend(std::iter::repeat_n('\\', 2 * slashes));
        arg.push('"');
    } else {
        arg.push_str(input);
    }
    // Each metacharacter added by the first pass also needs escaping on
    // the second, so batch commands require three carets instead of one.
    let mut escaped = String::new();
    for ch in arg.chars() {
        if " !%^&()<>|\"".contains(ch) {
            escaped.push_str(if batch { "^^^" } else { "^" });
        }
        escaped.push(ch);
    }
    escaped
}

fn sh_arg(input: &str) -> String {
    if input.is_empty() {
        return "''".into();
    }
    if !input.contains(|c: char| "\t\n\r \"#$&'()*;<>?\\\x60|~".contains(c)) {
        return input.to_owned();
    }
    let quoted = format!("'{}'", input.replace('\'', "'\\''"));
    quoted.trim_start_matches("''").replace("\\'''", "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_quotes_and_single_quote_cleanup() {
        for (input, expected) in [
            ("", "''"),
            ("plain", "plain"),
            ("a b", "'a b'"),
            ("'", r"\'"),
            ("'a'", r"\''a'\'"),
            ("a''b", r"'a'\'\''b'"),
            (r"one\two", r"'one\two'"),
            (r#"foo"bar"#, r#"'foo"bar'"#),
        ] {
            assert_eq!(sh_arg(input), expected, "{input:?}");
        }
    }

    #[test]
    fn cmd_quotes_and_backslashes_match_promise_spawn() {
        for (input, expected) in [
            ("", r#""""#),
            (r"a\", r"a\"),
            (r"a b\", r#"^"a^ b\\^""#),
            (r"a b\\", r#"^"a^ b\\\\^""#),
            (r#"foo"bar"#, r#"^"foo\^"bar^""#),
            (r#"a\"b"#, r#"^"a\\\^"b^""#),
            (r#"a\\"b"#, r#"^"a\\\\\^"b^""#),
            ("x!%&", "x^!^%^&"),
            ("a^b", "a^^b"),
        ] {
            assert_eq!(cmd_arg(input, false), expected, "{input:?}");
        }
        assert_eq!(cmd_arg("", true), r#""""#);
        assert_eq!(cmd_arg("a^b", true), "a^^^^b");
        assert_eq!(cmd_arg(r#"foo"bar"#, true), r#"^^^"foo\^^^"bar^^^""#);
    }

    #[test]
    fn only_explicit_batch_commands_get_a_second_escape_pass() {
        let args = ["a b".to_owned()];
        for script in [
            "tool.bat",
            "TOOL.CMD do-something",
            r#""C:\dir name\tool.Bat" -f"#,
            r"C:\dir^ name\tool.c^md",
        ] {
            let shell = r"C:\Windows\System32\CMD.exe";
            assert_eq!(
                render(shell, script, &args),
                format!(r#"{shell} /d /s /c {script} ^^^"a^^^ b^^^""#)
            );
        }
        assert_eq!(
            render("cmd", "tool.exe file.cmd", &args),
            r#"cmd /d /s /c tool.exe file.cmd ^"a^ b^""#
        );
        assert_eq!(
            render("/bin/sh", "tool.cmd", &args),
            "/bin/sh -c tool.cmd 'a b'"
        );
    }
}
