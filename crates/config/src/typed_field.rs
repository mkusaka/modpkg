//! Coerce npmrc fields before layer validation, as in config/lib/parse-field.js.
use crate::{env_replace, sources::parse_umask, type_defs::platform_path};
use chrono::{DateTime, NaiveDate};
use serde_json::{Number, Value};
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, PartialEq, Eq)]
pub enum Field {
    Undefined,
    /// UTC milliseconds since the Unix epoch, or an invalid date.
    Date(Option<i64>),
    Value(Value),
}

pub struct Parser<'a> {
    pub env: &'a BTreeMap<String, String>,
    pub home: &'a Path,
    pub cwd: &'a Path,
    pub windows: bool,
}

pub fn timestamp(s: &str) -> Option<i64> {
    // Date.parse fills omitted ISO date components even before a clock.
    // Only expand the date portion, keeping the ordinary zone validation.
    let expanded;
    let s = if let Some(index @ (4 | 7)) = s.find(['T', 't'])
        && s[..index].bytes().enumerate().all(|(i, b)| match i {
            4 => b == b'-',
            _ => b.is_ascii_digit(),
        })
    {
        let (date, clock) = s.split_at(index);
        let suffix = if index == 4 { "-01-01" } else { "-01" };
        expanded = format!("{date}{suffix}{clock}");
        expanded.as_str()
    } else {
        s
    };
    let normalized;
    let s = if matches!(s.as_bytes().get(10), Some(b'T' | b't'))
        && let Some((minute, rest)) = s.split_at_checked(16)
        && let Some(offset) = rest.find(['Z', 'z', '+', '-'])
    {
        // ECMAScript permits omitted seconds and compact numeric offsets.
        // Keep a zone mandatory here so host time zones cannot affect CI.
        let (seconds, zone) = rest.split_at(offset);
        let compact = zone.len() == 5 && zone.starts_with(['+', '-']) && zone.is_ascii();
        if !compact && !matches!(zone, "Z" | "z") && zone.as_bytes().get(3) != Some(&b':') {
            return None;
        }
        // ISO 24:00 is the following midnight. Even sub-millisecond
        // digits must be zero before applying the numeric offset.
        if let Some(day) = minute.strip_suffix("24:00") {
            if !matches!(seconds, "" | ":00")
                && !seconds
                    .strip_prefix(":00.")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b == b'0'))
            {
                return None;
            }
            return timestamp(&format!("{day}00:00{zone}"))?.checked_add(86_400_000);
        }
        if seconds.is_empty() || compact {
            let seconds = if seconds.is_empty() { ":00" } else { seconds };
            normalized = if compact {
                let (hour, mins) = zone.split_at(3);
                format!("{minute}{seconds}{hour}:{mins}")
            } else {
                format!("{minute}{seconds}{zone}")
            };
            normalized.as_str()
        } else {
            s
        }
    } else {
        s
    };
    if let Ok(d) = DateTime::parse_from_rfc3339(s).or_else(|_| DateTime::parse_from_rfc2822(s)) {
        // chrono represents leap seconds with an extra billion nanos.
        return (d.timestamp_subsec_nanos() < 1_000_000_000).then(|| d.timestamp_millis());
    }
    let date = match s.len() {
        4 => format!("{s}-01-01"),
        7 => format!("{s}-01"),
        _ => s.to_owned(),
    };
    NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
        .map(|d| d.and_utc().timestamp_millis())
}

pub(super) fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

// Number accepts power-of-two radix literals beyond the native integer
// width. Retain 60 high bits plus a sticky low bit before converting to
// binary64 so a nonzero tail breaks halfway ties in the right direction.
fn radix_number(digits: &str, radix: u32) -> Option<Number> {
    if let Ok(value) = u64::from_str_radix(digits, radix) {
        return if value <= modpkg_node_semver::MAX_SAFE_INTEGER {
            Some(value.into())
        } else {
            Number::from_f64(value as f64)
        };
    }
    let digits = digits.trim_start_matches('0');
    let width = radix.ilog2() as usize;
    let keep = 60 / width;
    if digits.len() <= keep || digits.len() > 1024_usize.div_ceil(width) {
        return None;
    }
    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let (head, tail) = digits.split_at(keep);
    let sticky = u64::from(tail.bytes().any(|b| b != b'0'));
    let high = u64::from_str_radix(head, radix).ok()? | sticky;
    let shift = (tail.len() * width) as i32;
    Number::from_f64(high as f64 * 2_f64.powi(shift))
}

/// Convert a finite npm numeric field, including hexadecimal and radix prefixes.
pub fn number(raw: &str) -> Option<Number> {
    let raw = raw.trim_matches(js_space);
    if raw.is_empty() {
        return Some(0.into());
    }
    if raw.starts_with('0') {
        let radix = match raw.as_bytes().get(1) {
            Some(b'x' | b'X') => Some(16),
            Some(b'b' | b'B') => Some(2),
            Some(b'o' | b'O') => Some(8),
            _ => None,
        };
        if let Some(radix) = radix {
            // from_str_radix allows a leading plus sign, while Number
            // accepts only radix digits after the JavaScript prefix.
            if raw[2..].starts_with('+') {
                return None;
            }
            return radix_number(&raw[2..], radix);
        }
    }
    if let Ok(n) = raw.parse::<i64>() {
        return if n.unsigned_abs() <= modpkg_node_semver::MAX_SAFE_INTEGER {
            Some(n.into())
        } else {
            Number::from_f64(n as f64)
        };
    }
    raw.parse::<f64>().ok().and_then(Number::from_f64)
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js uses +f for
// numeric definitions after JavaScript String.trim and isNaN checks.
#[test]
fn numeric_fields_trim_ecmascript_spaces_and_reject_signed_radix_digits() {
    for raw in ["\u{feff}0x10", "0B10000\u{a0}", "0o20", "+16"] {
        assert_eq!(number(raw), Some(Number::from(16)), "{raw}");
    }
    for raw in ["\u{85}16", "0x+10", "0B+10000", "0o+20", "-0x10"] {
        assert_eq!(number(raw), None, "{raw}");
    }
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js applies
// unary plus after isNaN. Check Number rounding and finite field limits.
#[test]
fn large_numeric_fields_round_once_across_decimal_and_radix_forms() {
    let base = 2_f64.powi(64);
    for (raw, expected) in [
        ("9007199254740993", 2_f64.powi(53)),
        ("-9007199254740993", -2_f64.powi(53)),
        ("0x20000000000001", 2_f64.powi(53)),
        ("0o2000000000000000000000", base),
        ("0x10000000000000800", base),
        ("0x10000000000000801", base + 4096.0),
        ("0x10000000000001800", base + 8192.0),
    ] {
        assert_eq!(number(raw), Number::from_f64(expected), "{raw}");
    }
    let binary = |n| format!("0b1{}", "0".repeat(n));
    assert_eq!(number(&binary(1023)), Number::from_f64(2_f64.powi(1023)));
    assert_eq!(number(&binary(1024)), None);
    assert_eq!(number(&format!("{}2", binary(80))), None);
    assert_eq!(number("0x0+10"), None);
}

impl Parser<'_> {
    pub fn parse(&self, key: &str, value: Value) -> Field {
        if !LISTS.contains(&key) {
            return self.scalar(key, value);
        }
        let parse_item = |item| match self.scalar(key, item) {
            Field::Value(v) => v,
            Field::Undefined => Value::Null,
            Field::Date(_) => unreachable!("no list-valued dates"),
        };
        let items = match value {
            Value::Array(items) => items.into_iter().map(parse_item).collect(),
            Value::String(s) => s
                .trim_matches(js_space)
                .split("\n\n")
                .map(Value::from)
                .map(parse_item)
                .collect(),
            other => return Field::Value(other),
        };
        Field::Value(Value::Array(items))
    }

    fn scalar(&self, key: &str, item: Value) -> Field {
        let Value::String(text) = item else {
            return Field::Value(item);
        };
        let text = text.trim_matches(js_space);
        if !STRINGS.contains(&key) && !PATHS.contains(&key) && !NUMBERS.contains(&key) {
            match text {
                "true" => return Field::Value(Value::Bool(true)),
                "false" => return Field::Value(Value::Bool(false)),
                "null" => return Field::Value(Value::Null),
                "undefined" => return Field::Undefined,
                "" if BOOLEANS.contains(&key) => return Field::Value(Value::Bool(true)),
                _ => {}
            }
        }
        let raw = env_replace(text, self.env);
        if key == "before" {
            return Field::Date(timestamp(&raw));
        }
        if PATHS.contains(&key) {
            let path = platform_path(&raw, self.home, self.cwd, self.windows);
            return Field::Value(Value::String(path.to_string_lossy().into_owned()));
        }
        if key == "umask"
            && raw != "0"
            && let Some(mask) = parse_umask(&raw)
        {
            return Field::Value(mask.into());
        }
        if NUMBERS.contains(&key)
            && let Some(n) = number(&raw)
        {
            return Field::Value(Value::Number(n));
        }
        Field::Value(Value::String(raw))
    }
}

/// The npm CLI validator receives a raw string. A single "0" is not
/// an octal string, even though an already parsed numeric zero is valid.
pub fn valid_umask_string(raw: &str) -> bool {
    raw != "0" && parse_umask(raw).is_some()
}

/// Options with custom validation or a union of unrelated literal types.
pub fn special_option(name: &str) -> bool {
    matches!(
        name,
        "before"
            | "https-proxy"
            | "init-author-url"
            | "init-version"
            | "init.author.url"
            | "init.version"
            | "local-address"
            | "lockfile-version"
            | "proxy"
            | "registry"
            | "replace-registry-host"
            | "umask"
    )
}

/// Options resolved relative to the current directory or home.
pub fn npm_path(name: &str) -> bool {
    PATHS.contains(&name)
}

/// The path definitions that also accept a null CLI value.
pub fn nullable_path(name: &str) -> bool {
    matches!(name, "edit-dir" | "extension-file" | "logs-dir")
}

/// CLI and npmrc boolean types share a single definition table.
pub fn npm_boolean(name: &str) -> bool {
    BOOLEANS.contains(&name)
}

/// Repeated occurrences of Array definitions retain argument order.
pub fn npm_array(name: &str) -> bool {
    LISTS.contains(&name)
}

/// Closed option sets from npm's definitions. The literal "null"
/// corresponds to the nullable choice accepted by nopt.
pub fn npm_choices(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "access" => &["null", "restricted", "public", "private"],
        "allow-directory" | "allow-file" | "allow-git" | "allow-remote" => &["all", "none", "root"],
        "also" => &["null", "dev", "development"],
        "audit-level" => &[
            "null", "info", "low", "moderate", "high", "critical", "none",
        ],
        "auth-type" => &["legacy", "web"],
        "install-strategy" => &["hoisted", "nested", "shallow", "linked"],
        "location" => &["global", "user", "project"],
        "loglevel" => &[
            "silent", "error", "warn", "notice", "http", "info", "verbose", "silly",
        ],
        "only" => &["null", "prod", "production"],
        "orgs-permission" => &["null", "read-only", "read-write", "no-access"],
        "packages-and-scopes-permission" => &[
            "null",
            "read-only",
            "read-write",
            "read-write-stage-only",
            "no-access",
        ],
        "sbom-format" => &["cyclonedx", "spdx"],
        "sbom-type" => &["library", "application", "framework"],
        _ => return None,
    })
}

/// Nullable string keys use the array-type lookahead, not the plain String rule.
pub fn nullable_string(name: &str) -> bool {
    matches!(
        name,
        "_auth"
            | "cert"
            | "cpu"
            | "key"
            | "libc"
            | "name"
            | "node-options"
            | "os"
            | "otp"
            | "password"
            | "script-shell"
            | "to"
            | "token-description"
    )
}

/// Number and `[null, Number]` definitions in the pinned npm CLI.
pub fn npm_number(name: &str) -> bool {
    NUMBERS.contains(&name)
}

pub fn nullable_number(name: &str) -> bool {
    matches!(
        name,
        "depth" | "expect-result-count" | "expires" | "min-release-age" | "which"
    )
}

/// Only a plain String definition releases a following option in nopt.
/// Union types that contain String have different lookahead rules.
pub fn npm_string(name: &str) -> bool {
    STRINGS.contains(&name)
        && !nullable_string(name)
        && !npm_array(name)
        && !matches!(name, "browser" | "replace-registry-host")
}

// Type memberships in the pinned workspaces/config/lib/definitions/definitions.js.
const LISTS: &[&str] = &[
    "allow-scripts",
    "ca",
    "cidr",
    "diff",
    "include",
    "min-release-age-exclude",
    "noproxy",
    "omit",
    "orgs",
    "package",
    "packages",
    "scopes",
    "workspace",
];
const NUMBERS: &[&str] = &[
    "cache-max",
    "cache-min",
    "depth",
    "diff-unified",
    "expect-result-count",
    "expires",
    "fetch-retries",
    "fetch-retry-factor",
    "fetch-retry-maxtimeout",
    "fetch-retry-mintimeout",
    "fetch-timeout",
    "logs-max",
    "maxsockets",
    "min-release-age",
    "searchlimit",
    "searchstaleness",
    "which",
];
const PATHS: &[&str] = &[
    "cache",
    "cafile",
    "edit-dir",
    "extension-file",
    "global-ignore-file",
    "globalconfig",
    "init-module",
    "init.module",
    "logs-dir",
    "node-gyp",
    "prefix",
    "provenance-file",
    "userconfig",
];
const STRINGS: &[&str] = &[
    "_auth",
    "allow-scripts",
    "browser",
    "ca",
    "call",
    "cert",
    "cidr",
    "cpu",
    "diff",
    "diff-dst-prefix",
    "diff-src-prefix",
    "editor",
    "git",
    "heading",
    "init-author-email",
    "init-author-name",
    "init-license",
    "init-type",
    "init.author.email",
    "init.author.name",
    "init.license",
    "key",
    "libc",
    "message",
    "min-release-age-exclude",
    "name",
    "node-options",
    "noproxy",
    "orgs",
    "os",
    "otp",
    "pack-destination",
    "package",
    "packages",
    "password",
    "patches-dir",
    "preid",
    "replace-registry-host",
    "save-prefix",
    "scope",
    "scopes",
    "script-shell",
    "searchexclude",
    "searchopts",
    "shell",
    "tag",
    "tag-version-prefix",
    "to",
    "token-description",
    "user-agent",
    "viewer",
    "workspace",
];
const BOOLEANS: &[&str] = &[
    "all",
    "allow-same-version",
    "allow-scripts-pending",
    "allow-scripts-pin",
    "allow-unused-patches",
    "audit",
    "bin-links",
    "browser",
    "bypass-2fa",
    "color",
    "commit-hooks",
    "dangerously-allow-all-scripts",
    "description",
    "dev",
    "diff-ignore-all-space",
    "diff-name-only",
    "diff-no-prefix",
    "diff-text",
    "dry-run",
    "engine-strict",
    "expect-results",
    "force",
    "foreground-scripts",
    "format-package-lock",
    "fund",
    "git-tag-version",
    "global",
    "global-style",
    "if-present",
    "ignore-existing",
    "ignore-extension",
    "ignore-patch-failures",
    "ignore-scripts",
    "include-attestations",
    "include-staged",
    "include-workspace-root",
    "init-private",
    "install-links",
    "json",
    "keep-edit-dir",
    "legacy-bundling",
    "legacy-peer-deps",
    "link",
    "long",
    "offline",
    "omit-lockfile-registry-resolved",
    "optional",
    "package-lock",
    "package-lock-only",
    "packages-all",
    "parseable",
    "prefer-dedupe",
    "prefer-offline",
    "prefer-online",
    "production",
    "progress",
    "provenance",
    "read-only",
    "rebuild-bundle",
    "save",
    "save-bundle",
    "save-dev",
    "save-exact",
    "save-optional",
    "save-peer",
    "save-prod",
    "sign-git-commit",
    "sign-git-tag",
    "strict-allow-scripts",
    "strict-npmrc",
    "strict-peer-deps",
    "strict-ssl",
    "timing",
    "unicode",
    "update-notifier",
    "usage",
    "version",
    "versions",
    "workspaces",
    "workspaces-update",
    "yes",
];
