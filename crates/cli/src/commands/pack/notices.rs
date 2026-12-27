//! npm/cli lib/utils/tar.js and format-bytes.js
use serde_json::Value;
fn bytes(n: u64, space: bool) -> String {
    let gap = if space { " " } else { "" };
    let (scale, unit) = match n {
        0..1000 => return format!("{n}{gap}B"),
        1000..999950 => (1000, "kB"),
        999950..999950000 => (1000000, "MB"),
        _ => (1000000000, "GB"),
    };
    let rounded = ((n as f64 / scale as f64) * 10.).round() / 10.;
    format!("{rounded:.1}{gap}{unit}")
}

pub(crate) fn report(data: &Value, unicode: bool) {
    let string = |key: &str| data[key].as_str().unwrap_or_default();
    let count = |key: &str| data[key].as_u64().unwrap_or_default();
    let label = if unicode { "📦 " } else { "package:" };
    eprintln!("mod notice");
    eprintln!(
        "mod notice {label} {}@{}",
        string("name"),
        string("version")
    );
    eprintln!("mod notice Tarball Contents");
    let files = data["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for file in files {
        if let Some(path) = file["path"]
            .as_str()
            .filter(|p| !p.starts_with("node_modules/"))
        {
            eprintln!(
                "mod notice {} {path}",
                bytes(file["size"].as_u64().unwrap_or_default(), false)
            );
        }
    }
    let bundled = data["bundled"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !bundled.is_empty() {
        eprintln!("mod notice Bundled Dependencies");
        for dep in bundled.iter().filter_map(Value::as_str) {
            eprintln!("mod notice {dep}");
        }
    }
    eprintln!("mod notice Tarball Details");
    for field in ["name", "version", "filename"] {
        eprintln!("mod notice {field}: {}", string(field));
    }
    eprintln!("mod notice package size: {}", bytes(count("size"), true));
    eprintln!(
        "mod notice unpacked size: {}",
        bytes(count("unpackedSize"), true)
    );
    eprintln!("mod notice shasum: {}", string("shasum"));
    let sri = string("integrity");
    eprintln!(
        "mod notice integrity: {}[...]{}",
        sri.get(..20).unwrap_or(sri),
        sri.get(80..).unwrap_or("")
    );
    if !bundled.is_empty() {
        eprintln!("mod notice bundled deps: {}", bundled.len());
        eprintln!(
            "mod notice bundled files: {}",
            count("entryCount").saturating_sub(files.len() as u64)
        );
        eprintln!("mod notice own files: {}", files.len());
    }
    eprintln!("mod notice total files: {}", count("entryCount"));
    eprintln!("mod notice");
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
