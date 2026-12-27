//! Command index and viewer hints from npm/cli lib/utils/npm-usage.js.
use super::COMMANDS;
use std::fmt::Write;

pub(super) fn viewer(configured: Option<&str>, windows: bool) -> &str {
    configured.unwrap_or(if windows { "browser" } else { "man" })
}

pub(super) fn render(viewer: &str, long: bool, columns: usize) -> String {
    let mut text = String::with_capacity(COMMANDS.len() * 18 + 384);
    writeln!(
        text,
        "mod {} — experimental npm-compatible package manager",
        env!("CARGO_PKG_VERSION")
    )
    .unwrap();
    text.push_str(modpkg_cli::npm::USAGE);
    if viewer == "browser" {
        text.push_str(" (in a browser)");
    }
    text.push_str("\n  mod --version\n  mod -l             Show usage for all commands\n");
    text.push_str("\nCommon commands\n  mod install [package...]\n  mod ci [--offline]\n  mod run <script> [-- args...]\n  mod pkg get [field...] [--json]\n");
    text.push_str("\nCommands\n");
    let mut commands = COMMANDS.to_vec();
    commands.sort_unstable_by_key(|item| item.0);
    if long {
        let width = commands.iter().map(|item| item.0.len()).max().unwrap_or(0);
        let indent = " ".repeat(5 + width);
        for (name, usage, description) in commands {
            writeln!(text, "    {name:width$} {description}").unwrap();
            writeln!(text, "{indent}Usage:").unwrap();
            let command = format!("mod {name} {usage}");
            for line in command.trim_end().lines() {
                writeln!(text, "{indent}  {}", line.trim_start()).unwrap();
            }
            text.push('\n');
        }
    } else {
        let names = commands.iter().map(|item| item.0);
        text.push_str(&command_names(names, columns));
        text.push_str("\n\n");
    }
    text.push_str("Compatibility is partial. Check command help for supported options.");
    text
}

fn command_names<'a>(commands: impl IntoIterator<Item = &'a str>, columns: usize) -> String {
    let mut text = String::new();
    let limit = if columns == 0 {
        60
    } else {
        columns.saturating_sub(16).clamp(24, 60)
    };
    // npm counts the first separator while wrapping, then strips it.
    let mut used = 0;
    for name in commands {
        if used == 0 {
            text.push_str("    ");
            used = 2;
        } else if used + name.len() + 2 < limit {
            text.push_str(", ");
            used += 2;
        } else {
            text.push_str(",\n    ");
            used = 0;
        }
        text.push_str(name);
        used += name.len();
    }
    if text.is_empty() {
        text.push_str("    ");
    }
    text
}

/// npm reference page only. Keep the native command guide and version separate.
pub(super) fn reference(
    commands: &[&str],
    viewer: &str,
    columns: usize,
    userconfig: &str,
    version: &str,
    base: &str,
) -> String {
    let browser = if viewer == "browser" {
        " (in a browser)"
    } else {
        ""
    };
    let names = command_names(commands.iter().copied(), columns);
    let mut text = String::from("npm <command>\n\nUsage:\n\n");
    for (example, description) in [
        ("install", "install all the dependencies in your project"),
        ("install <foo>", "add the <foo> dependency to your project"),
        ("test", "run this project's tests"),
        ("run <foo>", "run the script named <foo>"),
        ("<command> -h", "quick help on <command>"),
        ("-l", "display usage info for all commands"),
        ("help <term>", "search for help on <term>"),
        ("help npm", "more involved overview"),
    ] {
        let suffix = if example.starts_with("help ") {
            browser
        } else {
            ""
        };
        writeln!(text, "npm {example:15}{description}{suffix}").unwrap();
    }
    writeln!(text, "\nAll commands:\n\n{names}").unwrap();
    writeln!(text, "\nSpecify configs in the ini-formatted file:").unwrap();
    writeln!(text, "    {userconfig}").unwrap();
    writeln!(
        text,
        "or on the command line via: npm <command> --key=value"
    )
    .unwrap();
    writeln!(text, "\nMore configuration info: npm help config").unwrap();
    writeln!(text, "Configuration fields: npm help 7 config").unwrap();
    write!(text, "\nnpm@{version} {base}").unwrap();
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_usage() {
        let source = include_str!("../../../tests/fixtures/docs-basic-usage.json");
        let expected: String = serde_json::from_str(source).unwrap();
        let result = reference(
            &[],
            "man",
            0,
            "/some/config/file/.npmrc",
            "12.2.3",
            "/npm/root",
        );
        assert_eq!(
            result
                .replace("/some/config/file/.npmrc", "{USERCONFIG}")
                .replace("/npm/root", "{BASEDIR}")
                .replace("12.2.3", "{VERSION}"),
            expected
        );
    }

    #[test]
    fn with_browser() {
        let plain = render(viewer(None, false), false, 0);
        let browser = render(viewer(Some("browser"), false), false, 0);
        assert!(!plain.contains("(in a browser)"));
        assert!(browser.contains("(in a browser)"));
    }

    #[test]
    fn windows_uses_browser() {
        for setting in [None, Some("browser")] {
            let text = render(viewer(setting, true), false, 0);
            assert!(text.contains("(in a browser)"));
        }
    }

    #[test]
    fn includes_commands() {
        let short = render("man", false, 0);
        let long = render("man", true, 0);
        let commands = short.split_once("\nCommands\n").unwrap().1;
        let names = commands.split_once("\n\n").unwrap().0;
        let names: Vec<_> = names.split(',').map(str::trim).collect();
        let canonical: Vec<_> = crate::utils::cmd_list::NAMES
            .iter()
            .filter_map(|&(key, value)| (key == value).then_some(key))
            .collect();
        assert_eq!(names, canonical);
        for name in canonical {
            let has_detail = |text: &str| {
                text.lines().zip(text.lines().skip(1)).any(|(line, next)| {
                    let mut words = line.split_whitespace();
                    let title = words.next() == Some(name) && words.next().is_some();
                    title && next.trim() == "Usage:"
                })
            };
            assert!(!has_detail(&short), "{name}");
            assert!(has_detail(&long), "{name}");
            assert!(!long.contains(&format!(" {name},")), "{name}");
        }
    }

    #[test]
    fn wrapped_command_names() {
        // Compare the command sections of the pinned npm.js snapshots.
        let fixtures = include_str!("../../../tests/fixtures/usage-widths.json");
        let cases: Vec<(Vec<usize>, String)> = serde_json::from_str(fixtures).unwrap();
        for (columns, expected) in cases {
            for width in columns {
                let text = render("man", false, width);
                let commands = text.split_once("\nCommands\n").unwrap().1;
                assert_eq!(commands.split_once("\n\n").unwrap().0, expected, "{width}");
            }
        }
    }

    // npm/cli tap-snapshots/test/lib/npm.js.test.cjs (Artistic-2.0), including the
    // entire page around the command index and the configured paths.
    #[test]
    fn reference_widths() {
        let source = include_str!("../../../tests/fixtures/npm-usage-widths.json");
        let snapshots: std::collections::BTreeMap<usize, String> =
            serde_json::from_str(source).unwrap();
        let mut names: Vec<_> = COMMANDS.iter().map(|item| item.0).collect();
        names.sort_unstable();
        for width in [0, 1, 10, 24, 40, 41, 75, 76, 90, 100] {
            let page = reference(
                &names,
                "man",
                width,
                "/some/config/file/.npmrc",
                "12.2.3",
                "/npm/root",
            );
            assert_eq!(
                page.replace("/some/config/file/.npmrc", "{USERCONFIG}")
                    .replace("/npm/root", "{NPMROOT}")
                    .replace("12.2.3", "{VERSION}"),
                snapshots[&width],
                "column width {width}"
            );
        }
    }
}
