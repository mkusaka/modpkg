//! Human output from npm/cli lib/commands/view.js.
use super::{Value, format_bytes, interpolated, printable, truthy};
use std::io::IsTerminal;
use std::time::{SystemTime, UNIX_EPOCH};

fn age(when: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    relative_date(when, now as i64)
}

// npm/cli 7acc3775 node_modules/tiny-relative-date/src/factory.js and
// translations/en.js. Registry timestamps are milliseconds since the epoch.
fn relative_date(when: i64, now: i64) -> String {
    const DAY: i64 = 86_400_000;
    let seconds = |date| now.abs_diff(date).saturating_add(500) / 1000;
    let mut delta = seconds(when);
    if (86_401..604_800).contains(&delta) {
        // Use UTC midnight for the calendar-day window. The CLI builds
        // chrono without local timezone support.
        delta = seconds(when.div_euclid(DAY).saturating_mul(DAY));
    }
    let past = now >= when;
    let phrase = match delta {
        0..30 => return "just now".into(),
        30..60 => format!("{delta} seconds"),
        60..120 => "a minute".into(),
        120..3600 => format!("{} minutes", delta / 60),
        3600..7200 => "an hour".into(),
        7200..86_400 => format!("{} hours", delta / 3600),
        86_400..172_800 if past => return "yesterday".into(),
        86_400..172_800 => return "tomorrow".into(),
        172_800..604_800 => format!("{} days", delta / 86_400),
        604_800..1_209_600 => "a week".into(),
        1_209_600..2_592_000 => format!("{} weeks", delta / 604_800),
        2_592_000..5_184_000 => "a month".into(),
        5_184_000..31_536_000 => format!("{} months", delta / 2_592_000),
        31_536_000..63_072_000 => "a year".into(),
        _ => "over a year".into(),
    };
    let suffix = if past { "ago" } else { "from now" };
    format!("{phrase} {suffix}")
}

pub(super) fn paint(color: bool, n: u8, s: &str) -> String {
    let s = printable(s);
    if !color || s.is_empty() {
        return s;
    }
    let reset = if n == 2 { 22 } else { 39 };
    format!("\x1b[{n}m{s}\x1b[{reset}m")
}

// #prettyView constructs a complete string before output.standard prints it.
// Validate in display order so a malformed release cannot leak partial lines.
fn validate_summary(row: &Value, pack: &Value) -> Result<(), String> {
    if pack["dist-tags"].is_null() {
        return Err("Cannot convert undefined or null to object".into());
    }
    let license = &row["license"]["type"];
    if truthy(license) && !license.is_string() {
        return Err("license.toLowerCase is not a function".into());
    }
    let bad_list = |v: &Value| {
        v.as_str().is_some_and(|s| !s.is_empty()) || v.get("length").is_some_and(truthy)
    };
    if bad_list(&pack["keywords"]) {
        return Err("packu.keywords.map is not a function".into());
    }
    if row["dist"].is_null() {
        let value = if row.get("dist").is_some() {
            "null"
        } else {
            "undefined"
        };
        return Err(format!(
            "Cannot read properties of {value} (reading 'tarball')"
        ));
    }
    if bad_list(&pack["maintainers"]) {
        return Err("packu.maintainers.forEach is not a function".into());
    }
    if let Some(people) = pack["maintainers"].as_array()
        && people.iter().any(Value::is_null)
    {
        return Err("Cannot read properties of null (reading 'name')".into());
    }
    Ok(())
}

pub(super) fn summary(
    cfg: &modpkg_config::Config,
    name: &str,
    version: &str,
    row: &Value,
    pack: &Value,
    output: impl FnMut(String),
) -> Result<(), String> {
    validate_summary(row, pack)?;
    let mut lines = Vec::new();
    let mut emit = |line| lines.push(line);
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
    let style = |n, s: &str| paint(color, n, s);
    let cyan = |s: &str| style(36, s);
    let blue = |s: &str| style(34, s);
    let person = |v: &Value| -> Result<String, String> {
        // Chalk stringifies each field before unparsePerson tests email.
        let mut name = blue(&interpolated(v.get("name"))?);
        let email = interpolated(v.get("email"))?;
        if !email.is_empty() {
            name.push_str(&format!(" <{}>", style(2, &email)));
        }
        Ok(name)
    };
    let mut id = cyan(&format!("{name}@{version}"));
    if color {
        id = format!("\x1b[4m{id}\x1b[24m");
    }
    let license = row["license"]
        .as_str()
        .or_else(|| row["license"]["type"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Proprietary");
    let deps = row["dependencies"].as_object().filter(|m| !m.is_empty());
    let count = deps.map_or_else(|| "none".to_owned(), |m| m.len().to_string());
    let versions = row["versions"].as_array().map_or(0, Vec::len);
    emit(format!(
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
    ));
    if truthy(&row["description"]) {
        emit(printable(&interpolated(row.get("description"))?));
    }
    let site = row["homepage"]
        .get("url")
        .filter(|url| truthy(url))
        .unwrap_or(&row["homepage"]);
    if truthy(site) {
        emit(blue(&interpolated(Some(site))?));
    }
    if truthy(&row["deprecated"]) {
        let warning = if cfg.get("unicode") == Some("true") {
            " ⚠️ "
        } else {
            "!!"
        };
        emit(format!(
            "\n{}{warning} - {}",
            style(91, "DEPRECATED"),
            printable(&interpolated(row.get("deprecated"))?)
        ));
    }
    if let Some(words) = pack["keywords"].as_array().filter(|m| !m.is_empty()) {
        emit(format!(
            "\nkeywords: {}",
            words
                .iter()
                .map(|word| interpolated(Some(word)).map(|s| cyan(&s)))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        ));
    }
    // Object.keys() also exposes the indices of arrays and string shorthands.
    let indices = |length: usize| {
        use std::fmt::Write;

        let mut keys = String::new();
        for i in 0..length {
            if i != 0 {
                keys.push_str(", ");
            }
            write!(keys, "{i}").unwrap();
        }
        keys
    };
    let bins = match &row["bin"] {
        Value::Object(map) if !map.is_empty() => {
            let keys = map.keys().map(String::as_str).collect::<Vec<_>>();
            Some(keys.join(", "))
        }
        Value::Array(items) if !items.is_empty() => Some(indices(items.len())),
        Value::String(path) if !path.is_empty() => Some(indices(path.encode_utf16().count())),
        _ => None,
    };
    if let Some(bins) = bins {
        emit(format!("\nbin: {}", cyan(&bins)));
    }
    if let Some(dist) = row.get("dist") {
        emit("\ndist".to_string());
        for (key, color) in [("tarball", 34), ("shasum", 32)] {
            let value = interpolated(dist.get(key))?;
            emit(format!(".{key}: {}", style(color, &value)));
        }
        if truthy(&dist["integrity"]) {
            let hash = interpolated(dist.get("integrity"))?;
            emit(format!(".integrity: {}", style(32, &hash)));
        }
        if let Some(size) = dist
            .get("unpackedSize")
            .and_then(Value::as_u64)
            .filter(|s| *s > 0)
        {
            emit(format!(".unpackedSize: {}", blue(&format_bytes(size))));
        }
    }
    let more = |count: usize, limit: usize, emit: &mut dyn FnMut(String)| {
        if count > limit {
            emit(style(2, &format!("(...and {} more.)", count - limit)));
        }
    };
    if let Some(deps) = deps {
        emit("\ndependencies:".to_string());
        emit(
            deps.iter()
                .take(24)
                .map(|(key, val)| {
                    interpolated(Some(val)).map(|v| format!("{}: {}", blue(key), printable(&v)))
                })
                .collect::<Result<Vec<_>, _>>()?
                .join(", "),
        );
        more(deps.len(), 24, &mut emit);
    }
    if let Some(people) = pack["maintainers"].as_array().filter(|p| !p.is_empty()) {
        emit("\nmaintainers:".to_string());
        for p in people {
            emit(format!("- {}", person(p)?));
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
            .map(|(k, v)| interpolated(Some(v)).map(|value| (k, value)))
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_cached_key(|(tag, v)| {
            std::cmp::Reverse((
                tag.as_str() == "latest",
                // V8 parses Date.parse(timeMap[version] || 0) as Jan 1, 2000.
                time(v).unwrap_or(946_684_800_000),
                tag.encode_utf16().collect::<Vec<_>>(),
            ))
        });
        emit("\ndist-tags:".to_string());
        for (tag, v) in entries.iter().take(5) {
            emit(format!("{}: {}", blue(tag), printable(v)));
        }
        more(entries.len(), 5, &mut emit);
    }
    if truthy(&row["_npmUser"]) || truthy(&pack["time"]) {
        let mut line = String::from("published");
        if let Some(t) = time(version) {
            line.push_str(&format!(" {}", cyan(&age(t))));
        }
        if truthy(&row["_npmUser"]) {
            line.push_str(&format!(" by {}", person(&row["_npmUser"])?));
        }
        emit(format!("\n{line}"));
    }
    lines.into_iter().for_each(output);
    Ok(())
}

// npm/cli test/lib/commands/view.js "package with semver range" masks
// publication times in snapshots. Keep the time and thresholds fixed here.
#[cfg(test)]
#[test]
fn relative_publication_dates_match_tiny_relative_date() {
    for (elapsed, expected) in [
        (29_499_i64, "just now"),
        (29_500, "30 seconds ago"),
        (59_500, "a minute ago"),
        (3_599_000, "59 minutes ago"),
        (3_600_000, "an hour ago"),
        (86_400_000, "yesterday"),
        (86_401_000, "2 days ago"),
        (604_800_000, "a week ago"),
        (2_592_000_000, "a month ago"),
        (31_536_000_000, "a year ago"),
        (63_072_000_000, "over a year ago"),
        (-60_000, "a minute from now"),
        (-86_400_000, "tomorrow"),
        (-63_072_000_000, "over a year from now"),
    ] {
        assert_eq!(relative_date(-elapsed, 0), expected, "{elapsed}");
    }
}
