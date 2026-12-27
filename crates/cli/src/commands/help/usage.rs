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
    text.push_str("\nUsage:\n  mod <command> [options]\n  mod help <command>");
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
        let limit = if columns == 0 {
            60
        } else {
            columns.saturating_sub(16).clamp(24, 60)
        };
        // npm counts the first separator while wrapping, then strips it.
        let mut used = 0;
        for (name, _, _) in commands {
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
        text.push_str("\n\n");
    }
    text.push_str("Compatibility is partial. Check command help for supported options.");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
