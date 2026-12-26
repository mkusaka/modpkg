//! Script and executable suggestions from npm/cli lib/utils/did-you-mean.js.
use serde_json::Value;

fn close(input: &str, candidate: &str) -> bool {
    // Bound the cost of comparing long script names from a manifest.
    if input.is_empty() || input.len() > 256 || candidate.len() > 512 {
        return false;
    }
    let input = input.encode_utf16().collect::<Vec<_>>();
    let mut distances: Vec<usize> = (0..=input.len()).collect();
    for (i, c) in candidate.encode_utf16().enumerate() {
        let mut diagonal = distances[0];
        distances[0] = i + 1;
        for (j, &unit) in input.iter().enumerate() {
            let old = distances[j + 1];
            distances[j + 1] = (old.min(distances[j]) + 1).min(diagonal + usize::from(unit != c));
            diagonal = old;
        }
    }
    distances[input.len()] * 5 < input.len() * 2
}

pub fn suggest(pkg: &Value, event: &str) -> String {
    let mut best = vec![];
    let mut commands = super::super::help::COMMANDS
        .iter()
        .filter(|(cmd, _, _)| *cmd != event && close(event, cmd))
        .collect::<Vec<_>>();
    commands.sort_by_key(|(cmd, _, _)| *cmd);
    for (cmd, _, desc) in commands {
        best.push(format!("  mod {cmd} # {desc}"));
    }
    for field in ["scripts", "bin"] {
        if let Some(fields) = pkg[field].as_object() {
            for name in fields
                .keys()
                .filter(|name| !name.chars().any(char::is_control) && close(event, name))
            {
                if field == "bin" {
                    best.push(format!("  mod exec {name} # run the \"{name}\" command"));
                } else if !matches!(name.as_str(), "stop" | "start" | "test" | "restart") {
                    best.push(format!(
                        "  mod run {name} # run the \"{name}\" package script"
                    ));
                }
                if best.len() >= 3 {
                    break;
                }
            }
        }
    }
    if best.is_empty() {
        return String::new();
    }
    best.truncate(3);
    let which = if best.len() == 1 {
        "this"
    } else {
        "one of these"
    };
    format!("\n\nDid you mean {which}?\n{}", best.join("\n"))
}
