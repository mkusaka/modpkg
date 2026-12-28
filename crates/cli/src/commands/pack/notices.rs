//! npm/cli lib/utils/tar.js and format-bytes.js
use serde_json::Value;
use std::collections::HashSet;
fn bytes(n: u64, space: bool) -> String {
    let gap = if space { " " } else { "" };
    let (scale, unit) = match n {
        0..1000 => return format!("{n}{gap}B"),
        1000..999950 => (1000, "kB"),
        999950..999950000 => (1000000, "MB"),
        _ => (1000000000, "GB"),
    };
    // toFixed rounds the original binary value. Multiplying by ten
    // can move a value slightly below a midpoint onto that midpoint.
    let value = n as f64 / scale as f64;
    let tenths = value * 10.;
    let rounded = if tenths.fract() == 0.5 && value.mul_add(10., -tenths) < 0. {
        tenths.floor()
    } else {
        tenths.round()
    } / 10.;
    format!("{rounded:.1}{gap}{unit}")
}

pub(crate) fn report(data: &Value, unicode: bool) {
    report_group(data, unicode, false, &mut None);
}

/// npm/cli display.js keeps notice keys for one command, except at
/// verbose and silly levels. Share the keys across all packed archives.
pub(super) fn report_group(
    data: &Value,
    unicode: bool,
    color: bool,
    seen: &mut Option<HashSet<(bool, String)>>,
) {
    // log.notice(title) and log.notice("", message) are distinct,
    // even for the blank lines at the start and end of the first report.
    let mut write = |title: bool, text: String| {
        let key = (title, text);
        if seen.as_ref().is_some_and(|keys| keys.contains(&key)) {
            return;
        }
        let (heading, body) = if title {
            (key.1.as_str(), "")
        } else {
            ("", key.1.as_str())
        };
        let prefix = modpkg_cli::display::log_prefix("mod", "notice", heading, color);
        for line in modpkg_cli::error_message::terminal(body).split('\n') {
            if line.is_empty() {
                eprintln!("{prefix}");
            } else {
                eprintln!("{prefix} {line}");
            }
        }
        if let Some(keys) = seen.as_mut() {
            keys.insert(key);
        }
    };
    macro_rules! notice {
        ($($arg:tt)*) => { write(false,format!($($arg)*)) };
    }
    let string = |key: &str| data[key].as_str().unwrap_or_default();
    let count = |key: &str| data[key].as_u64().unwrap_or_default();
    let label = if unicode { "📦 " } else { "package:" };
    write(true, String::new());
    notice!("{label} {}@{}", string("name"), string("version"));
    write(true, "Tarball Contents".into());
    let files = data["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !files.is_empty() {
        // lib/utils/tar.js sends the entire table as one multiline notice.
        let mut rows = String::new();
        for file in files {
            if let Some(path) = file["path"]
                .as_str()
                .filter(|path| !path.starts_with("node_modules/"))
            {
                if !rows.is_empty() {
                    rows.push('\n');
                }
                rows.push_str(&bytes(file["size"].as_u64().unwrap_or_default(), false));
                rows.push(' ');
                rows.push_str(path);
            }
        }
        write(false, rows);
    }
    let bundled = data["bundled"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !bundled.is_empty() {
        write(true, "Bundled Dependencies".into());
        for dep in bundled.iter().filter_map(Value::as_str) {
            notice!("{dep}");
        }
    }
    write(true, "Tarball Details".into());
    for field in ["name", "version", "filename"] {
        notice!("{field}: {}", string(field));
    }
    notice!("package size: {}", bytes(count("size"), true));
    notice!("unpacked size: {}", bytes(count("unpackedSize"), true));
    notice!("shasum: {}", string("shasum"));
    let sri = string("integrity");
    notice!(
        "integrity: {}[...]{}",
        sri.get(..20).unwrap_or(sri),
        sri.get(80..).unwrap_or("")
    );
    if !bundled.is_empty() {
        notice!("bundled deps: {}", bundled.len());
        notice!(
            "bundled files: {}",
            count("entryCount").saturating_sub(files.len() as u64)
        );
        notice!("own files: {}", files.len());
    }
    notice!("total files: {}", count("entryCount"));
    write(false, String::new());
}

#[test]
fn units() {
    for (n, s) in [
        (0, "0 B"),
        (1, "1 B"),
        (10, "10 B"),
        (999, "999 B"),
        (1000, "1.0 kB"),
        (1001, "1.0 kB"),
        (1150, "1.1 kB"),
        (1250, "1.3 kB"),
        (1_150_000, "1.1 MB"),
        (1_250_000_000, "1.3 GB"),
        (1500, "1.5 kB"),
        (999999, "1.0 MB"),
        (1000000, "1.0 MB"),
        (999999999, "1.0 GB"),
        (1000000000, "1.0 GB"),
        (999949, "999.9 kB"),
        (999950, "1.0 MB"),
        (999950000, "1.0 GB"),
    ] {
        assert_eq!(bytes(n, true), s);
        assert_eq!(bytes(n, false), s.replace(' ', ""));
    }
}
