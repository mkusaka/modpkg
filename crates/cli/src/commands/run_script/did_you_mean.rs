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
    for (cmd, desc) in DESCRIPTIONS.iter() {
        if cmd != event && close(event, cmd) {
            best.push(format!("  mod {cmd} # {desc}"));
        }
    }
    for field in ["scripts", "bin"] {
        if best.len() >= 3 {
            break;
        }
        if let Some(fields) = pkg[field].as_object() {
            for name in fields
                .keys()
                .filter(|name| !name.chars().any(char::is_control) && close(event, name))
            {
                if field == "bin" {
                    best.push(format!(
                        "  mod exec {name} # run the \"{name}\" command from either this or a remote npm package"
                    ));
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
