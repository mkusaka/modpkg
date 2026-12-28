//! Script and executable suggestions from npm/cli lib/utils/did-you-mean.js.
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

// npm prints the command class description, not the local help summary.
// Read the same embedded reference as --usage once across workspace errors.
static DESCRIPTIONS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let mut descriptions = BTreeMap::new();
    for source in [
        include_str!("../help/topics.json"),
        include_str!("../help/subcommands.json"),
    ] {
        let topics: BTreeMap<String, Value> =
            serde_json::from_str(source).expect("embedded command reference");
        for (name, topic) in topics {
            let description = topic[0].as_str().expect("command description");
            descriptions.insert(name, description.to_owned());
        }
    }
    descriptions
});

fn close(input: &[u16], candidate: &str, distances: &mut [usize]) -> bool {
    // npm uses UTF-16 lengths and a strict distance < length * 0.4.
    // Reject impossible lengths before filling the reusable work row.
    let limit = (input.len() * 2 - 1) / 5;
    // A UTF-16 unit needs at most three UTF-8 bytes. Only reject byte
    // lengths that cannot fit within the allowed edit distance.
    if candidate.len() > 3 * (input.len() + limit)
        || input.len().abs_diff(candidate.encode_utf16().count()) > limit
    {
        return false;
    }
    for (i, distance) in distances.iter_mut().enumerate() {
        *distance = i;
    }
    for (i, c) in candidate.encode_utf16().enumerate() {
        let mut diagonal = distances[0];
        distances[0] = i + 1;
        for (j, &unit) in input.iter().enumerate() {
            let old = distances[j + 1];
            distances[j + 1] = (old.min(distances[j]) + 1).min(diagonal + usize::from(unit != c));
            diagonal = old;
        }
    }
    distances[input.len()] <= limit
}

pub fn suggest(pkg: &Value, event: &str) -> String {
    // Bound the work row in the same units as the distance calculation.
    const MAX_UNITS: usize = 256;
    let input = event.encode_utf16().take(MAX_UNITS + 1).collect::<Vec<_>>();
    if input.is_empty() || input.len() > MAX_UNITS {
        return String::new();
    }
    let mut distances = vec![0; input.len() + 1];
    let mut best = vec![];
    for (cmd, desc) in DESCRIPTIONS.iter() {
        if cmd != event && close(&input, cmd, &mut distances) {
            best.push(format!("  mod {cmd} # {desc}"));
        }
    }
    for field in ["scripts", "bin"] {
        if best.len() >= 3 {
            break;
        }
        if let Some(fields) = pkg[field].as_object() {
            // Object.keys enumerates array indices before ordinary strings.
            // Keep only three numeric and three insertion-order candidates.
            let mut indices = Vec::with_capacity(4);
            let mut names = Vec::with_capacity(3);
            for name in fields.keys() {
                let index = if name.starts_with('+') || (name.starts_with('0') && name.len() > 1) {
                    None
                } else {
                    name.parse::<u32>()
                        .ok()
                        .filter(|&number| number != u32::MAX)
                };
                if (index.is_none() && names.len() == 3)
                    || name.chars().any(|c| c.is_control() && c != '\t')
                    || !close(&input, name, &mut distances)
                {
                    continue;
                }
                if let Some(index) = index {
                    indices.push((index, name));
                    indices.sort_unstable();
                    indices.truncate(3);
                } else if field != "scripts"
                    || !matches!(name.as_str(), "stop" | "start" | "test" | "restart")
                {
                    names.push(name);
                }
            }
            for name in indices.into_iter().map(|(_, name)| name).chain(names) {
                if field == "bin" {
                    best.push(format!(
                        "  mod exec {name} # run the \"{name}\" command from either this or a remote npm package"
                    ));
                } else {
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

#[cfg(test)]
mod tests {
    use super::suggest;
    use serde_json::{Value, json};

    #[test]
    fn with_package() {
        let pkg = json!({
            "bin":{"npx":"exists"},
            "scripts":{"install":"exists","posttest":"exists"}
        });
        assert!(suggest(&pkg, "nistall").contains("mod install"));
        let names = suggest(&pkg, "sttest");
        let command = names.find("mod test").unwrap();
        assert!(command < names.find("mod run posttest").unwrap());
        let binary = suggest(&pkg, "npxx");
        assert!(binary.contains("mod exec npx"));
        assert!(binary.ends_with("from either this or a remote npm package"));
        assert_eq!(suggest(&pkg, "qwuijbo"), "");
    }

    #[test]
    fn index_keys_precede_insertion_order_and_distance_uses_utf16() {
        let pkg = json!({"scripts":{"123x":"x","1239":"x","1232":"x","1230":"x"}});
        let suggestions = suggest(&pkg, "1234");
        let labels: Vec<_> = suggestions
            .lines()
            .filter_map(|line| line.strip_prefix("  mod run "))
            .map(|line| line.split_once(' ').unwrap().0)
            .collect();
        assert_eq!(labels, ["1230", "1232", "1239"]);
        let pkg = json!({"scripts":{"🦀b":"x","ab":"x"}});
        assert!(suggest(&pkg, "🦀a").contains("mod run 🦀b"));
        assert!(!suggest(&pkg, "aa").contains("mod run ab"));
    }

    // npm/cli test/lib/commands/run.js "script suggestions". The same
    // one-character typo should match even when both names exceed 512 bytes.
    #[test]
    fn multibyte_script_suggestions_use_the_utf16_work_limit() {
        let prefix = "確認".repeat(100);
        let script = format!("{prefix}b");
        let pkg = json!({"scripts":{(script.clone()):"echo ok"}});
        let result = suggest(&pkg, &format!("{prefix}a"));
        assert_eq!(
            result,
            format!(
                "\n\nDid you mean this?\n  mod run {script} # run the \"{script}\" package script"
            )
        );
        let over = "確認".repeat(129);
        assert!(suggest(&pkg, &over).is_empty());
    }

    #[test]
    fn without_package() {
        assert!(suggest(&Value::Null, "nistall").contains("mod install"));
    }

    #[test]
    fn missing_fields() {
        let pkg = json!({"name":"missing-bin"});
        assert!(suggest(&pkg, "nistall").contains("mod install"));
    }

    #[test]
    fn limit_and_lifecycle_exclusions() {
        let pkg = json!({
            "scripts":{"start":"x","star":"x","starts":"x","smart":"x"},
            "bin":{"start":"x"}
        });
        let names = suggest(&pkg, "start");
        assert_eq!(names.lines().filter(|s| s.starts_with("  mod ")).count(), 3);
        assert!(!names.contains("mod run start #"));
        assert!(!names.contains("mod exec start"));
    }
}
