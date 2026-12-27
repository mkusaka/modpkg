//! Human output from npm/cli lib/commands/view.js.
use super::{Value, format_bytes, printable};
use std::time::{SystemTime, UNIX_EPOCH};

fn age(when: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let seconds = now.saturating_sub(when.max(0) as u64 / 1000);
    for (unit, duration) in [
        ("year", 31536000),
        ("month", 2592000),
        ("week", 604800),
        ("day", 86400),
        ("hour", 3600),
        ("minute", 60),
        ("second", 1),
    ] {
        if seconds >= duration {
            let count = seconds / duration;
            return format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" });
        }
    }
    "just now".into()
}

fn paint(color: bool, n: u8, s: &str) -> String {
    let s = printable(s);
    if !color {
        return s;
    }
    let reset = if n == 2 { 22 } else { 39 };
    format!("\x1b[{n}m{s}\x1b[{reset}m")
}

pub(super) fn summary(
    cfg: &modpkg_config::Config,
    name: &str,
    version: &str,
    row: &Value,
    pack: &Value,
) {
    let color = matches!(cfg.get("color"), Some("always" | "true"));
    let style = |n, s: &str| paint(color, n, s);
    let cyan = |s: &str| style(36, s);
    let blue = |s: &str| style(34, s);
    let person = |v: &Value| {
        let mut name = blue(v["name"].as_str().unwrap_or_default());
        if let Some(email) = v["email"].as_str() {
            name.push_str(&format!(" <{}>", style(2, email)));
        }
        name
    };
    let mut id = cyan(&format!("{name}@{version}"));
    if color {
        id = format!("\x1b[4m{id}\x1b[24m");
    }
    let license = row["license"]
        .as_str()
        .or_else(|| row["license"]["type"].as_str())
        .unwrap_or("Proprietary");
    let deps = row["dependencies"].as_object().filter(|m| !m.is_empty());
    let count = deps.map_or_else(|| "none".to_owned(), |m| m.len().to_string());
    let versions = row["versions"].as_array().map_or(0, Vec::len);
    println!(
        "\n{id} | {} | deps: {} | versions: {}",
        style(
            if license.trim().eq_ignore_ascii_case("proprietary") {
                31
            } else {
                32
            },
            license
        ),
        cyan(&count),
        cyan(&versions.to_string())
    );
    if let Some(text) = row["description"].as_str() {
        println!("{}", printable(text));
    }
    if let Some(site) = row["homepage"]["url"]
        .as_str()
        .or_else(|| row["homepage"].as_str())
    {
        println!("{}", blue(site));
    }
    if row["deprecated"] == true || row["deprecated"].as_str().is_some_and(|v| !v.is_empty()) {
        let warning = if cfg.get("unicode") == Some("true") {
            " ⚠️ "
        } else {
            "!!"
        };
        println!(
            "\n{}{warning} - {}",
            style(91, "DEPRECATED"),
            printable(row["deprecated"].as_str().unwrap_or("true"))
        );
    }
    if let Some(words) = pack["keywords"].as_array().filter(|m| !m.is_empty()) {
        println!(
            "\nkeywords: {}",
            words
                .iter()
                .filter_map(Value::as_str)
                .map(cyan)
                .collect::<Vec<_>>()
                .join(", ")
        );
    } else if let Some(words) = row["keywords"].as_array().filter(|m| !m.is_empty()) {
        println!(
            "\nkeywords: {}",
            words
                .iter()
                .filter_map(Value::as_str)
                .map(cyan)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if let Some(bin) = row["bin"].as_object().filter(|m| !m.is_empty()) {
        println!(
            "\nbin: {}",
            cyan(
                &bin.keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        );
    }
    if let Some(dist) = row["dist"].as_object() {
        println!("\ndist");
        for key in ["tarball", "shasum", "integrity"] {
            if let Some(s) = dist.get(key).and_then(Value::as_str) {
                println!(
                    ".{key}: {}",
                    style(if key == "tarball" { 34 } else { 32 }, s)
                );
            }
        }
        if let Some(size) = dist
            .get("unpackedSize")
            .and_then(Value::as_u64)
            .filter(|s| *s > 0)
        {
            println!(".unpackedSize: {}", blue(&format_bytes(size)));
        }
    }
    let more = |count: usize, limit: usize| {
        if count > limit {
            println!("{}", style(2, &format!("(...and {} more.)", count - limit)));
        }
    };
    if let Some(deps) = deps {
        println!("\ndependencies:");
        println!(
            "{}",
            deps.iter()
                .take(24)
                .filter_map(|(key, val)| Some(format!(
                    "{}: {}",
                    blue(key),
                    printable(val.as_str()?)
                )))
                .collect::<Vec<_>>()
                .join(", ")
        );
        more(deps.len(), 24);
    }
    if let Some(people) = pack["maintainers"].as_array().filter(|p| !p.is_empty()) {
        println!("\nmaintainers:");
        for p in people {
            println!("- {}", person(p));
        }
    }
    let time = |version: &str| {
        pack["time"][version]
            .as_str()
            .and_then(modpkg_npm_pick_manifest::timestamp)
    };
    if let Some(tags) = pack["dist-tags"].as_object() {
        let mut entries = tags
            .iter()
            .filter_map(|(k, v)| Some((k, v.as_str()?)))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(tag, v)| {
            std::cmp::Reverse((
                tag.as_str() == "latest",
                time(v).unwrap_or(0),
                tag.to_string(),
            ))
        });
        println!("\ndist-tags:");
        for (tag, v) in entries.iter().take(5) {
            println!("{}: {}", blue(tag), printable(v));
        }
        more(entries.len(), 5);
    }
    if row["_npmUser"].is_object() || pack["time"].is_object() {
        let mut line = String::from("published");
        if let Some(t) = time(version) {
            line.push_str(&format!(" {}", cyan(&age(t))));
        }
        if row["_npmUser"].is_object() {
            line.push_str(&format!(" by {}", person(&row["_npmUser"])));
        }
        println!("\n{line}");
    }
}

pub(super) fn inspect(value: &Value, color: bool) -> String {
    match value {
        Value::String(s) => paint(
            color,
            32,
            &format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        ),
        Value::Array(values) => {
            if values.is_empty() {
                return "[]".into();
            }
            let items = values.iter().map(|v| inspect(v, color)).collect::<Vec<_>>();
            let line = format!("[ {} ]", items.join(", "));
            if line.len() > 80 {
                format!("[\n  {}\n]", items.join(",\n  "))
            } else {
                line
            }
        }
        Value::Object(m) => {
            if m.is_empty() {
                "{}".into()
            } else {
                format!(
                    "{{ {} }}",
                    m.iter()
                        .map(|(k, v)| format!("{}: {}", printable(k), inspect(v, color)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        _ => paint(color, 33, &value.to_string()),
    }
}
