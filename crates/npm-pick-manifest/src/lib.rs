//! Port of npm-pick-manifest/lib/index.js. See LICENSE.md.
use chrono::{DateTime, NaiveDate};
use modpkg_node_semver::{Options as ParseOptions, Range, SemVer};
use modpkg_npm_package_arg::{Kind, resolve};
use serde_json::{Map, Value};
use std::{fmt, path::Path};

#[derive(Clone, Debug)]
pub struct Options {
    pub default_tag: String,
    /// Inclusive Unix millisecond timestamp.
    pub before: Option<i64>,
    /// The caller supplies the active Node version when checking engines.
    pub node_version: Option<String>,
    pub npm_version: Option<String>,
    pub include_staged: bool,
    pub avoid: Option<String>,
    pub avoid_strict: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            default_tag: "latest".into(),
            before: None,
            node_version: None,
            npm_version: None,
            include_staged: false,
            avoid: None,
            avoid_strict: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub wanted: String,
    pub versions: Vec<String>,
    pub avoid: Option<String>,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

pub fn timestamp(date: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(date)
        .or_else(|_| DateTime::parse_from_rfc2822(date))
        .map(|v| v.timestamp_millis())
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|v| v.and_utc().timestamp_millis())
        })
}

const TIME_CLIP: u64 = 8_640_000_000_000_000;

// npm's isBefore uses Date.parse for packument times. ECMAScript accepts
// zoned ISO dates with minute precision and rejects leap seconds. Keep
// these rules local to selection, independent of the public timestamp parser.
fn publication_time(date: &str) -> Option<i64> {
    // Date-only Z forms use the legacy parser, which accepts padding.
    // Preserve the original input for strict ISO timestamps with a T.
    // V8's legacy date tokenizer accepts Unicode space separators and
    // BOM, but not NEXT LINE, LINE SEPARATOR or PARAGRAPH SEPARATOR.
    let space = |c: char| {
        c == '\u{feff}' || c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
    };
    // Legacy day, clock and zone parsers split on ASCII separators.
    // Keep ordinary packument timestamps borrowed. Converting an inner
    // separator to a space still leaves a strict ISO clock invalid.
    let normalized;
    let date = if !date.is_ascii() || date.contains(['\u{b}', '\u{c}']) {
        normalized = date.replace(space, " ");
        normalized.as_str()
    } else {
        date
    };
    let named = date.trim_ascii();
    let date = if named.len() != date.len()
        && named.ends_with(['Z', 'z'])
        && !named.contains(['T', 't'])
    {
        named
    } else {
        date
    };
    // With a terminal Z and no other fields, V8 treats years 0..99
    // as legacy numbers. Bare ISO years without Z retain their year.
    if matches!(date.len(), 5 | 8)
        && let Some(year) = date.strip_suffix(['Z', 'z'])
        && let Some(short) = year.strip_prefix("+0000").or(year.strip_prefix("00"))
        && short.len() == 2
        && short.bytes().all(|b| b.is_ascii_digit())
    {
        let n = short.parse::<u32>().ok()?;
        let (year, month) = match n {
            1..=12 => (2001, n),
            13..=31 => return None,
            0 | 32..=49 => (2000 + n as i32, 1),
            _ => (1900 + n as i32, 1),
        };
        let day = NaiveDate::from_ymd_opt(year, month, 1)?;
        return Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    }
    let bytes = named.as_bytes();
    let separator = |i: usize| {
        matches!(
            bytes.get(i),
            Some(b' ' | b'-' | b',' | b'.' | b'/' | b'\t' | b'\r' | b'\n')
        )
    };
    if (bytes.first().is_some_and(u8::is_ascii_alphabetic)
        || separator(1)
        || separator(2)
        || (separator(4) && bytes.get(5).is_some_and(u8::is_ascii_alphabetic)))
        && let Some(ms) = js_date_string(named)
    {
        return Some(ms);
    }
    let legacy = legacy_day(named);
    let date = legacy.as_deref().unwrap_or(date);
    if date.starts_with(['+', '-']) {
        let (year, tail) = date.split_at_checked(7)?;
        if year == "-000000"
            || !year[1..].bytes().all(|b| b.is_ascii_digit())
            || !matches!(tail, "" | "Z" | "z") && !tail.starts_with(['-', 'T', 't'])
        {
            return None;
        }
        // The Gregorian calendar repeats every 400 years. Parse a
        // four-digit equivalent before shifting the result so even the
        // Date.parse limits outside chrono's date range are representable.
        let year = year.parse::<i64>().ok()?;
        let equivalent = 2000 + year.rem_euclid(400);
        let cycles = (year - equivalent) / 400;
        let ms = publication_time(&format!("{equivalent}{tail}"))?;
        let shifted = ms + cycles * 146_097 * 86_400_000;
        return (shifted.unsigned_abs() <= TIME_CLIP).then_some(shifted);
    }
    // V8 accepts explicit zone names and offsets on space-separated dates.
    // ISO timestamps with a literal T must still use Z or a numeric offset.
    let zoned;
    let date = if let Some((day, rest)) = date.trim_ascii().split_at_checked(10)
        && !day.starts_with("00")
        && iso_day_fields(day)
        && rest.starts_with(|c: char| c == ',' || c.is_ascii_whitespace())
        && let Some((clock, zone)) = legacy_clock_zone(rest)
    {
        zoned = if clock.trim_ascii().is_empty() {
            format!("{day}T00:00{zone}")
        } else {
            legacy_time(day, clock, &zone)?
        };
        zoned.as_str()
    } else {
        date
    };
    // V8 accepts a terminal UTC marker on date-only release times. Leave
    // times with a clock intact and avoid the legacy two-digit year rules.
    let date = date
        .strip_suffix(['Z', 'z'])
        .filter(|day| !day.starts_with("00") && iso_day_fields(day))
        .unwrap_or(date);
    // Missing ISO month and day fields also default to January and 1
    // when followed by a time. Expand only the exact YYYY and YYYY-MM
    // shapes before applying the ordinary time and offset checks.
    let prefix = match date.as_bytes().get(4) {
        None | Some(b'T' | b't') => 4,
        Some(b'-') if matches!(date.as_bytes().get(7), None | Some(b'T' | b't')) => 7,
        _ => return publication_timestamp(date).or_else(|| rollover_timestamp(date)),
    };
    let (day, time) = date.split_at_checked(prefix)?;
    if !iso_day_fields(day) {
        return None;
    }
    let suffix = if prefix == 4 { "-01-01" } else { "-01" };
    publication_timestamp(&format!("{day}{suffix}{time}"))
}

// V8 accepts a one-digit month or day in a legacy date with an explicit
// zone. Never pad an ISO timestamp with a T separator, or infer local time.
fn legacy_day(date: &str) -> Option<String> {
    if matches!(date.as_bytes().get(10), Some(b'T' | b't'))
        && date.as_bytes().get(7) == Some(&b'-')
    {
        return None;
    }
    let end = date
        .bytes()
        .take(11)
        .position(|b| b.is_ascii_whitespace() || matches!(b, b',' | b'Z' | b'z'))?;
    if end < 5 {
        return None;
    }
    let (day, tail) = date.split_at_checked(end)?;
    // The legacy parser accepts dotted dates and a comma before the
    // clock. Leave the explicit zone check to the caller.
    let (first, rest) = day.split_once(['/', '-', '.'])?;
    let (second, last) = rest.split_once(['/', '-', '.'])?;
    // With three short fields Date.parse puts the year last unless
    // the first number is zero or greater than 31. The pivot is 50.
    if clock_field(first) && clock_field(second) && clock_field(last) {
        let (year, month, day) = match first.parse::<u16>().ok()? {
            0 | 32.. => (first, second, last),
            _ => (last, first, second),
        };
        let short = year.parse::<u16>().ok()?;
        let year = short + if short < 50 { 2000 } else { 1900 };
        return Some(format!("{year}-{month:0>2}-{day:0>2}{tail}"));
    }
    // V8 reads a short first field as a month when the year comes last.
    // Keep already-normalized YYYY-MM-DD on the ISO path.
    let (year, month, day) = if last.len() == 4 {
        (last, first, second)
    } else if end == 10 && !day.contains(['/', '.']) {
        return None;
    } else {
        (first, second, last)
    };
    if year.len() != 4
        || year.starts_with("00")
        || !year.bytes().all(|b| b.is_ascii_digit())
        || !clock_field(month)
        || !clock_field(day)
    {
        return None;
    }
    Some(format!("{year}-{month:0>2}-{day:0>2}{tail}"))
}

// Date.prototype.toString includes a local display name in parentheses.
// The explicit GMT offset, not that name or the host time zone, determines
// the instant. Date.parse also ignores a mismatched day of the week.
fn without_zone_label(date: &str) -> Option<&str> {
    let date = date.trim_ascii_end();
    let Some((stamp, labels)) = date.split_once('(') else {
        return Some(date);
    };
    // V8 skips balanced trailing comments on legacy dates, including
    // adjacent and nested labels. Reject any trailing non-comment text.
    let mut depth = 1_usize;
    for byte in labels.bytes() {
        match byte {
            b'(' => depth += 1,
            b')' if depth > 0 => depth -= 1,
            _ if depth == 0 && !byte.is_ascii_whitespace() => return None,
            _ => {}
        }
    }
    (depth == 0).then(|| stamp.trim_ascii_end())
}

fn js_date_string(date: &str) -> Option<i64> {
    let date = without_zone_label(date)?;
    let normalized;
    let date = if date.contains(['\t', '\r', '\n']) {
        normalized = date.replace(['\t', '\r', '\n'], " ");
        normalized.as_str()
    } else {
        date
    };
    let (name, rest) = date.split_once([' ', ',']).unwrap_or_default();
    let days = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let weekday_name = days
        .iter()
        .any(|day| name.eq_ignore_ascii_case(day) || name.eq_ignore_ascii_case(&day[..3]));
    let date = if weekday_name {
        // Date.toUTCString can have a stale weekday in registry metadata.
        if date[name.len()..].starts_with(',')
            && let Ok(date) = DateTime::parse_from_rfc2822(rest.trim_ascii_start())
        {
            let valid = date.timestamp_subsec_nanos() < 1_000_000_000;
            return valid.then(|| date.timestamp_millis());
        }
        rest
    } else {
        date
    };
    // Keep punctuation in the clock untouched. Legacy calendars accept
    // commas, periods and slashes between fields without spaces.
    let separator = [' ', '-', ',', '.', '/'];
    let padding = |c: char| c == ',' || c.is_ascii_whitespace();
    let (first, rest) = date.trim_start_matches(padding).split_once(separator)?;
    let (second, rest) = rest.trim_start_matches(padding).split_once(separator)?;
    let rest = rest.trim_start_matches(padding);
    // An explicit named zone can follow the last digit directly
    // (01-Jan-2024Z). Do not infer a zone for a host-local date.
    let (third, suffix) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit())?);
    // Unix date and git log put the clock before the year. Require
    // the explicit zone on either side of the year to stay host-independent.
    let reordered;
    let (third, rest) = if suffix.starts_with(':') && clock_field(third) {
        let mut fields = rest.split_ascii_whitespace();
        let clock = fields.next()?;
        let a = fields.next()?;
        let b = fields.next()?;
        if fields.next().is_some() {
            return None;
        }
        let (year, zone) = if a.bytes().all(|c| c.is_ascii_digit()) {
            (a, b)
        } else {
            (b, a)
        };
        reordered = format!(" {clock} {zone}");
        (year, reordered.as_str())
    } else {
        (third, suffix)
    };
    if !rest.starts_with([' ', ',']) && !rest.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let (month, first_number) = if first.bytes().all(|c| c.is_ascii_digit()) {
        (second, first)
    } else {
        (first, second)
    };
    // A named month leaves two numeric fields. As with a numeric
    // calendar, zero or a number above 31 identifies a year.
    let number = |field: &str| {
        if field.len() > 4 || !field.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        field.parse::<u16>().ok()
    };
    let (day, year) = match (number(first_number)?, number(third)?) {
        (day @ 1..=31, year) | (year, day @ 1..=31) => (day, year),
        _ => return None,
    };
    let year = match year {
        y @ 0..=49 => 2000 + y,
        y @ 50..=99 => 1900 + y,
        y => y,
    };
    let month = if month.eq_ignore_ascii_case("Sept") {
        "Sep"
    } else {
        month
    };
    let date = format!("{month} 01 {year:04}");
    let date = NaiveDate::parse_from_str(&date, "%b %d %Y")
        .or_else(|_| NaiveDate::parse_from_str(&date, "%B %d %Y"))
        .ok()?
        .checked_add_days(chrono::Days::new(u64::from(day - 1)))?;
    let (clock, zone) = if rest.starts_with([' ', ',']) {
        legacy_clock_zone(rest)?
    } else {
        ("", legacy_zone(rest, false)?)
    };
    let iso = if clock.trim_ascii().is_empty() {
        format!("{date}T00:00{zone}")
    } else {
        legacy_time(&date.to_string(), clock, &zone)?
    };
    publication_timestamp(&iso)
}

// npm/npm-pick-manifest 32e5062c test/index.js "accepts opts.before
// option to do date-based cutoffs" with Date.toString release times.
#[test]
fn unicode_padding_is_limited_to_legacy_publication_dates() {
    let midnight = timestamp("2024-01-01T00:00:00Z");
    for space in ['\u{b}', '\u{feff}', '\u{a0}', '\u{2007}', '\u{3000}'] {
        let padded = format!("{space}2024-01-01Z{space}");
        assert_eq!(publication_time(&padded), midnight);
        let iso = format!("{space}2024-01-01T00:00:00Z{space}");
        assert_eq!(publication_time(&iso), None);
    }
    for space in ['\u{85}', '\u{2028}', '\u{2029}'] {
        assert_eq!(publication_time(&format!("{space}2024-01-01Z")), None);
    }
}

// The named-date cases also exercise selection on either side of the cutoff.
#[test]
fn date_strings_use_the_recorded_offset_at_an_inclusive_cutoff() {
    use serde_json::json;

    let ms = timestamp("2024-01-01T01:02:03Z").unwrap();
    let mut pack = json!({
        "name":"demo",
        "dist-tags":{"latest":"2.0.0"},
        "versions":{"1.0.0":{"version":"1.0.0"},"2.0.0":{"version":"2.0.0"}},
        "time":{"1.0.0":"2023-12-01T00:00:00Z"}
    });
    for date in [
        "Mon Jan 01 2024 10:02:03 GMT+0900 (Japan Standard Time)",
        "Sun Dec 31 2023 17:02:03 GMT-0800 (Pacific Standard Time)",
        "Tue Jan 01 2024 01:02:03 GMT+0000 (Coordinated Universal Time)",
        "Tue, 01 Jan 2024 01:02:03 GMT",
        "Wed, 01 Jan 2024 10:02:03 +0900",
        "Mon, 31 Dec 2023 17:02:03 -0800",
        "Jan 1 2024 01:02:03 GMT",
        "January 1, 2024 10:02:03 GMT+0900",
        "1 Jan 2024 01:02:03 GMT +0000",
        "2024-01-01 10:02:03 UTC +09:00",
        " 2024-01-01 10:02:03 GMT+0900 ",
        "\t2024-01-01 10:02:03 GMT+0900\r\n",
        "\u{feff}2024-01-01 10:02:03 GMT+0900\u{3000}",
        "\u{a0}Tue, 01 Jan 2024 01:02:03 GMT\u{2007}",
        "Jan\u{3000}1\u{a0}2024\u{feff}01:02:03 GMT",
        "2024-01-01\u{b}01:02:03\u{c}GMT",
        "2024-01-01\u{a0}01:02:03\u{2007}GMT",
        "2024-01-01,10:02:03 GMT+0900",
        "Jan,1,2024,10:02:03 GMT+0900",
        "2024-01-01 10:02:03 GMT  +09:00",
        "Dec 31, 2023 17:02:03 PST",
        "Mon Jan 1 2024 01:02:03 UTC",
        "Mon Jan  1 2024 01:02:03 UTC",
        "Mon Jan  1 01:02:03 2024 GMT",
        "Mon Jan  1 10:02:03 +0900 2024",
        "Sun Dec 31 17:02:03 PST 2023",
        "Sun Dec 31 17:02:03 2023 GMT-0800",
        "Jan   1,  2024  01:02:03 UTC",
        "Mon, Jan 1 2024 01:02:03 UTC",
        "Mon Jan 1, 2024 1:2:3Z",
        "Jan 1, 2024 01:02:03Z (UTC)",
        "January 01 2024 02:02:03 +0100",
        "1 January 2024 01:02:03 UTC",
        "01-Jan-2024 01:02:03 GMT",
        "1-January-2024 10:02:03 +0900",
        "Tue, 01-Jan-2024 01:02:03 GMT",
        "Saturday, 01-Jan-2024 01:02:03 GMT",
        "Friday, 01 Jan 2024 01:02:03 GMT",
        "Jan-01-2024 01:02:03 UTC",
        "2024 Jan 01 01:02:03 GMT",
        "2024-January-1 10:02:03 +0900",
        "2023-Dec-31 17:02:03 PST",
        "Tue, 2024 Jan 01 01:02:03 UTC",
        "01 Jan 2024 10:02:03 GMT+0900 (Japan Standard Time)",
        "31 December 2023 17:02:03 PST",
        "Mon 1 Jan 2024 01:02:03Z",
        "Tue, 01 January 2024 01:02:03 GMT",
        "2024-01-01 10:02:03 GMT+0900 (Japan Standard Time)",
        "2023/12/31 17:02:03 -0800 (Pacific Standard Time)",
        "2024-01-01 01:02:03Z (UTC)",
        "2024-01-01 10:02:03 +0900(JST)",
        "2024-01-01 01:02:03 GMT  (UTC)",
        "2024-01-01 10:02:03 GMT+0900 (Japan (JST))",
        "2024-01-01 01:02:03 GMT (UTC) (winter)",
    ] {
        pack["time"]["2.0.0"] = date.into();
        for (before, expected) in [(ms - 1, "1.0.0"), (ms, "2.0.0")] {
            let options = Options {
                before: Some(before),
                ..Options::default()
            };
            let picked = pick_manifest(&pack, "*", &options).unwrap();
            assert_eq!(picked["version"], expected, "{date}");
        }
    }
    assert_eq!(publication_time("2024-01-01T01:02:03Z (UTC)"), None);
    assert_eq!(publication_time("Jan 1 2024 01:02:03 JST"), None);
    assert_eq!(publication_time("2024-01-01 01:02:03 GMT (UTC) x"), None);
    assert_eq!(publication_time("2024-01-01T01:02:03Z(UTC)"), None);
    assert_eq!(publication_time("Jan 1 2024 +0100"), None);
    let midnight = timestamp("2024-01-01T00:00:00Z");
    assert_eq!(publication_time("January 1, 2024 UTC"), midnight);
    assert_eq!(publication_time("1 January 2024 GMT"), midnight);
    assert_eq!(publication_time("Mon Jan  1 2024 GMT"), midnight);
    for raw in [
        "Jan 1 2024Z",
        "01-Jan-2024Z",
        "Jan-01-2024UTC",
        "2024-Jan-1z",
        "1 Jan 2024GMT",
        "1 Jan 2024z (UTC)",
    ] {
        assert_eq!(publication_time(raw), midnight, "{raw}");
    }
    assert_eq!(publication_time("1 Jan 2024PST"), timestamp("2024-01-01T08:00:00Z"));
    assert_eq!(publication_time("Jan-01-2024+0500"), None);
    // Date.parse and new Date agree at the rolled-over publication boundary.
    for (raw, day) in [
        ("Feb 31, 2024 GMT", "2024-03-02"),
        ("2024-Feb-31Z", "2024-03-02"),
        ("31 February 2024 02:00:00 +0200", "2024-03-02"),
        ("Fri, 31 Feb 2024 00:00:00 GMT", "2024-03-02"),
        ("February 29 2023 10:00:00 GMT+1000", "2023-03-01"),
        ("31 Apr 2024Z", "2024-05-01"),
    ] {
        assert_eq!(publication_time(raw), timestamp(day), "{raw}");
    }
    assert_eq!(publication_time("32 April 2024Z"), None);
    assert_eq!(publication_time("Nov 00 2024 GMT"), None);
    for raw in [
        "  January 1, 2024 00:00:00 UTC",
        "   Mon Jan 01 2024 00:00:00 GMT",
        " \t01-Jan-2024Z",
        "Jan\t1\t2024 GMT",
        "01\tJan\t2024 00:00:00 GMT",
        "Mon,\t01\tJan 2024 00:00:00 GMT",
        "Mon,01 Jan 2024 00:00:00 GMT",
        "Monday,Jan 1,2024 UTC",
        "1 Jan,2024 GMT",
        "January 1,2024 GMT",
        "Jan,1,2024 GMT",
        "Jan,1,2024,UTC",
        "2024-01-01,GMT",
        "1,Jan 2024 GMT",
        "01,Jan,2024 GMT",
        "2024,Jan,1 GMT",
        "1 Jan 2024 GMT +00:00",
    ] {
        assert_eq!(publication_time(raw), midnight, "{raw}");
    }
}

// A space-separated date can have an offset directly on the clock.
// Leave T-separated ISO strings to the stricter two-digit field parser.
fn zero_zone(name: &str) -> bool {
    ["GMT", "UTC", "UT", "Z"]
        .iter()
        .any(|zone| name.eq_ignore_ascii_case(zone))
}

fn legacy_clock_zone(rest: &str) -> Option<(&str, std::borrow::Cow<'_, str>)> {
    // A comma can separate the clock from its date. Normalize only
    // this boundary, leaving punctuation inside the clock untouched.
    let rest = without_zone_label(rest)?.trim_start_matches(',');
    let (clock, token) = rest
        .rsplit_once(|c: char| c.is_ascii_whitespace())
        .unwrap_or(("", rest));
    // A separated zero-offset zone accepts a numeric adjustment even
    // without a clock. Keep rejecting a bare offset after a date.
    let prefix = clock.trim_ascii_end();
    if token.starts_with(['+', '-'])
        && let Some((time, name)) = prefix.rsplit_once(|c: char| c.is_ascii_whitespace())
        && zero_zone(name)
    {
        return Some((time, legacy_zone(token, true)?));
    }
    if let Some(zone) = legacy_zone(token, !clock.trim_ascii().is_empty()) {
        return Some((clock, zone));
    }
    let (time, suffix) = token.split_at(token.find(['Z', 'z', '+', '-'])?);
    if !time.contains(':') || !time.ends_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((rest.strip_suffix(suffix)?, legacy_zone(suffix, true)?))
}

fn clock_field(s: &str) -> bool {
    (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

// V8 accepts a space-separated AM/PM marker and unpadded fields
// in the legacy clock. Convert to 24-hour time before applying the zone.
fn legacy_time(day: &str, clock: &str, zone: &str) -> Option<String> {
    let mut fields = clock.split_ascii_whitespace();
    let time = fields.next()?;
    let (hours, rest) = time.split_once(':')?;
    let (minutes, seconds) = rest.split_at(rest.find(':').unwrap_or(rest.len()));
    if !clock_field(hours) || !clock_field(minutes) {
        return None;
    }
    let mut hour = hours.parse::<u8>().ok()?;
    // Repeated AM/PM tokens set the same offset. The final one wins.
    let mut offset = None;
    for marker in fields {
        offset = Some(if marker.eq_ignore_ascii_case("pm") {
            12
        } else if marker.eq_ignore_ascii_case("am") {
            0
        } else {
            return None;
        });
    }
    if let Some(offset) = offset {
        if hour > 12 {
            return None;
        }
        hour = hour % 12 + offset;
    }
    if let Some(rest) = seconds.strip_prefix(':') {
        let (second, fraction) = rest.split_at(rest.find('.').unwrap_or(rest.len()));
        if !second.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // V8 truncates legacy clocks to milliseconds before checking
        // 24:00. The ISO parser checks all supplied fractional digits.
        let fraction = if let Some(digits) = fraction.strip_prefix('.') {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            &fraction[..fraction.len().min(4)]
        } else {
            fraction
        };
        let seconds = if rest.is_empty() {
            0
        } else {
            second.parse::<u8>().ok()?
        };
        return Some(format!(
            "{day}T{hour:02}:{minutes:0>2}:{seconds:02}{fraction}{zone}"
        ));
    }
    Some(format!("{day}T{hour:02}:{minutes:0>2}{zone}"))
}

fn legacy_zone(zone: &str, has_clock: bool) -> Option<std::borrow::Cow<'_, str>> {
    // V8's legacy date parser treats these abbreviations as fixed
    // offsets, regardless of the host time zone and daylight saving.
    for (name, offset) in [
        ("EDT", "-04:00"),
        ("EST", "-05:00"),
        ("CDT", "-05:00"),
        ("CST", "-06:00"),
        ("MDT", "-06:00"),
        ("MST", "-07:00"),
        ("PDT", "-07:00"),
        ("PST", "-08:00"),
    ] {
        if zone.eq_ignore_ascii_case(name) {
            return Some(offset.into());
        }
    }
    let (name, rest) = zone.split_at(zone.find(['+', '-']).unwrap_or(zone.len()));
    let offset = if zero_zone(name) {
        if rest.is_empty() {
            return Some("Z".into());
        }
        rest
    } else if has_clock {
        zone
    } else {
        return None;
    };
    // A legacy offset can omit an hour's leading zero or the minutes.
    // ISO dates with a T separator do not pass through this parser.
    let (sign, digits) = offset.split_at_checked(1)?;
    if !matches!(sign, "+" | "-") || !digits.is_ascii() {
        return None;
    }
    let (hours, minutes) = match digits.split_once(':') {
        Some(pair) => pair,
        None if digits.len() <= 2 => (digits, "00"),
        None => digits.split_at(digits.len() - 2),
    };
    if !clock_field(hours) || !clock_field(minutes) {
        return None;
    }
    if hours.len() == 2 && offset.len() >= 5 && minutes.len() == 2 {
        return Some(offset.into());
    }
    Some(format!("{sign}{hours:0>2}:{minutes:0>2}").into())
}

// npm/npm-pick-manifest 32e5062c lib/index.js isBefore uses Date.parse.
#[test]
fn legacy_clocks_accept_attached_zones_and_truncate_before_midnight_rollover() {
    for (clock, iso) in [
        ("1:2Z", "2024-01-01T01:02:00Z"),
        ("1:2:3z", "2024-01-01T01:02:03Z"),
        ("1:02+3", "2023-12-31T22:02:00Z"),
        ("1:02+0330", "2023-12-31T21:32:00Z"),
        ("1:02+03:30", "2023-12-31T21:32:00Z"),
        ("01:02:03 UT+1", "2024-01-01T00:02:03Z"),
        ("01:02:03 z +0100", "2024-01-01T00:02:03Z"),
        ("01:02:03Z-0800", "2024-01-01T09:02:03Z"),
        ("UT +0100", "2023-12-31T23:00:00Z"),
        ("Z+0100", "2023-12-31T23:00:00Z"),
        ("1:02:03.004-5", "2024-01-01T06:02:03.004Z"),
        ("24:00:00.0009 GMT", "2024-01-02T00:00:00Z"),
        ("24:00:00.0001Z", "2024-01-02T00:00:00Z"),
    ] {
        let date = format!("2024-01-01 {clock}");
        assert_eq!(publication_time(&date), timestamp(iso), "{clock}");
    }
    for invalid in [
        "2024-01-01T1:2Z",
        "2024-01-01T01:02:03Z+0100",
        "2024-01-01 PST+0100",
        "2024-01-01T24:00:00.0009Z",
        "2024-01-01 24:00:00.001 UTC",
        "2024-01-01 24:00:00.000x GMT",
    ] {
        assert_eq!(publication_time(invalid), None, "{invalid}");
    }
}

// npm/npm-pick-manifest 32e5062c lib/index.js isBefore compares
// Date.parse(verTimes[ver]) against the inclusive millisecond cutoff.
#[test]
fn legacy_slash_dates_keep_the_explicit_zone() {
    for (legacy, iso) in [
        ("2026/02/28 13:04 UTC", "2026-02-28T13:04:00Z"),
        ("2024-2/3Z", "2024-02-03"),
        ("2024/2/3 UTC", "2024-02-03"),
        ("2/3/2024 UTC", "2024-02-03"),
        ("02-03-2024Z", "2024-02-03"),
        ("2/29/2024 1:02 PM UTC", "2024-02-29T13:02:00Z"),
        ("02/31/2024Z", "2024-03-02"),
        ("2024/02-03Z", "2024-02-03"),
        ("2024.02.03Z", "2024-02-03"),
        ("1/1/00Z", "2000-01-01"),
        ("12/31/49Z", "2049-12-31"),
        ("12-31-50Z", "1950-12-31"),
        ("12/31/99 23:59 GMT", "1999-12-31T23:59:00Z"),
        ("32/12/31Z", "2032-12-31"),
        ("00/12/31Z", "2000-12-31"),
        ("01-Jan-49 GMT", "2049-01-01"),
        ("Jan 1 50 UTC", "1950-01-01"),
        ("32 Jan 1 GMT", "2032-01-01"),
        ("Jan 99 1 GMT", "1999-01-01"),
        ("Jan 1 0050 GMT", "1950-01-01"),
        ("0001 Jan 2 GMT", "2002-01-01"),
        ("01/Jan/2024 UTC", "2024-01-01"),
        ("Jan. 1, 2024 GMT", "2024-01-01"),
        ("01.Sept.2024 UTC", "2024-09-01"),
        ("01 Sept. 2024 UTC", "2024-09-01"),
        ("2.3.2024 01:02:03 UTC", "2024-02-03T01:02:03Z"),
        ("2/3/2024, 1:02 PM UTC", "2024-02-03T13:02:00Z"),
        ("2024/02/03,10:02:03 +0900", "2024-02-03T01:02:03Z"),
        ("2026/2/8 13:04 UTC", "2026-02-08T13:04:00Z"),
        ("2026/02/8 13:04 UTC", "2026-02-08T13:04:00Z"),
        ("2026/2/08 GMT", "2026-02-08T00:00:00Z"),
        ("2026-2-8 1:04 PM EST", "2026-02-08T18:04:00Z"),
        ("2026-02-8Z", "2026-02-08T00:00:00Z"),
        ("2026/2/31 13:04 UTC", "2026-03-03T13:04:00Z"),
        (" 2026/02/28 13:04 UTC ", "2026-02-28T13:04:00Z"),
        ("2026/02/28\t13:04:05 +0530", "2026-02-28T07:34:05Z"),
        ("2026/02/28\n1:04 PM EST", "2026-02-28T18:04:00Z"),
        (" 2026/02/28Z ", "2026-02-28T00:00:00Z"),
        ("2026/02/28 13:04:05 +0530", "2026-02-28T07:34:05Z"),
        ("2026/02/28 1:04 PM EST", "2026-02-28T18:04:00Z"),
        ("2026/02/28 GMT", "2026-02-28T00:00:00Z"),
        ("2026/02/31 13:04 UTC", "2026-03-03T13:04:00Z"),
    ] {
        assert_eq!(publication_time(legacy), timestamp(iso), "{legacy}");
    }
    assert_eq!(publication_time("2026/02/28T13:04Z"), None);
    assert_eq!(publication_time("31/12/2024 UTC"), None);
    assert_eq!(publication_time("31/12/99Z"), None);
    assert_eq!(publication_time("99-12-31T00:00Z"), None);
    assert_eq!(publication_time("1/2/2024T01:02Z"), None);
    for date in ["2026/2/08T13:04Z", "2026-2-08T13:04Z"] {
        assert_eq!(publication_time(date), None, "{date}");
    }
}

// npm/npm-pick-manifest 32e5062c lib/index.js isBefore uses Date.parse.
// These expanded ISO dates cover negative years, leap days and TimeClip.
#[test]
fn expanded_years_shift_whole_gregorian_cycles_before_clipping() {
    for (date, expected) in [
        ("+010000", 253_402_300_800_000),
        ("0000Z", 946_684_800_000),
        (" 0001Z ", 978_307_200_000),
        (" 2024-01-01z\n", 1_704_067_200_000),
        (" 2024-02Z ", 1_706_745_600_000),
        ("+000012z", 1_007_164_800_000),
        ("0050Z", -631_152_000_000),
        ("+010000Z", 253_402_300_800_000),
        ("-000001z", -62_198_755_200_000),
        ("+010000-02-29T12:00-0400", 253_407_456_000_000),
        ("-000001-01-01T00:00Z", -62_198_755_200_000),
        ("-000004-02-29", -62_288_352_000_000),
        ("+275760-09-13T00:00:00.000Z", 8_640_000_000_000_000),
        ("-271821-04-20T00:00Z", -8_640_000_000_000_000),
    ] {
        assert_eq!(publication_time(date), Some(expected), "{date}");
    }
    for invalid in [
        "-000000-01-01T00:00Z",
        "+000013Z",
        "0031Z",
        "+275760-09-13T00:00:00.001Z",
        "-271821-04-19T23:59:59.999Z",
    ] {
        assert_eq!(publication_time(invalid), None, "{invalid}");
    }
}

fn iso_day_fields(day: &str) -> bool {
    matches!(day.len(), 4 | 7 | 10)
        && day.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

// V8 Date.parse accepts ISO day fields up to 31 even in short months.
// Retry only a failed full ISO date. Day 28 exists in every month, so
// the normal time, zone and end-of-day validation can still be used.
fn rollover_timestamp(date: &str) -> Option<i64> {
    let (day, time) = date.split_at_checked(10)?;
    if !time.is_empty() && !time.starts_with(['T', 't', ' ']) {
        return None;
    }
    if !iso_day_fields(day) {
        return None;
    }
    let extra = match &day[8..] {
        "29" => 1,
        "30" => 2,
        "31" => 3,
        _ => return None,
    };
    publication_timestamp(&format!("{}28{time}", &day[..8]))?.checked_add(extra * 86_400_000)
}

fn publication_timestamp(date: &str) -> Option<i64> {
    if matches!(date.as_bytes().get(10), Some(b'T' | b't' | b' '))
        && date.as_bytes().get(13) == Some(&b':')
    {
        let (minute, suffix) = date.split_at_checked(16)?;
        // Date.parse accepts 24:00 as the next midnight, but only if
        // every supplied second and fractional digit is zero.
        if let Some(day) = minute.strip_suffix("24:00") {
            let (seconds, zone) = suffix.split_at(suffix.find(['Z', 'z', '+', '-'])?);
            if !matches!(seconds, "" | ":00")
                && !seconds
                    .strip_prefix(":00.")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b == b'0'))
            {
                return None;
            }
            return zoned_time(&format!("{day}00:00"), ":00", zone)?.checked_add(86_400_000);
        }
        if suffix.starts_with(":60") {
            return None;
        }
        if matches!(suffix, "Z" | "z")
            || (matches!(suffix.len(), 5 | 6) && suffix.starts_with(['+', '-']))
        {
            return zoned_time(minute, ":00", suffix);
        }
        // Date.parse also accepts compact offsets after fractional seconds.
        if suffix.starts_with(':')
            && let Some(offset) = suffix.find(['+', '-'])
        {
            let (seconds, zone) = suffix.split_at(offset);
            if zone.len() == 5 {
                return zoned_time(minute, seconds, zone);
            }
        }
    }
    timestamp(date)
}

fn zoned_time(minute: &str, seconds: &str, zone: &str) -> Option<i64> {
    if zone.len() == 5 && zone.is_ascii() {
        let (hours, minutes) = zone.split_at(3);
        return timestamp(&format!("{minute}{seconds}{hours}:{minutes}"));
    }
    timestamp(&format!("{minute}{seconds}{zone}"))
}

// Adjacent releases often declare identical engines. Keep one borrowed
// result per selection, scoped to its Node and npm versions.
fn engine_ok<'a>(manifest: &'a Value, o: &Options, last: &mut Option<(&'a Value, bool)>) -> bool {
    if o.node_version.is_none() && o.npm_version.is_none() {
        return true;
    }
    let Some(engines) = manifest.get("engines") else {
        return true;
    };
    if let Some((previous, result)) = *last
        && previous == engines
    {
        return result;
    }
    let result = modpkg_npm_install_checks::engine_compatible(
        manifest,
        o.npm_version.as_deref(),
        o.node_version.as_deref(),
        false,
    );
    *last = Some((engines, result));
    result
}

// npm/npm-pick-manifest 32e5062c test/index.js "prefers versions that
// satisfy the engines requirement", with repeated Node and npm ranges.
#[test]
fn repeated_engine_requirements_are_local_to_one_selection() {
    use serde_json::json;

    let mut pack = json!({"name":"demo","dist-tags":{"latest":"1.4.0"},"versions":{}});
    for i in 0..6 {
        let version = format!("1.{i}.0");
        let node = if i < 4 { ">=10" } else { ">=14" };
        let npm = if i < 2 { ">=6" } else { ">=8" };
        let engines = json!({"node":node,"npm":npm});
        pack["versions"][&version] = json!({"name":"demo","version":version,"engines":engines});
    }
    for (node, npm, expected) in [
        ("12.0.0", "6.0.0", "1.1.0"),
        ("12.0.0", "8.0.0", "1.3.0"),
        ("14.0.0", "8.0.0", "1.4.0"),
        ("9.0.0", "8.0.0", "1.5.0"),
    ] {
        let options = Options {
            node_version: Some(node.into()),
            npm_version: Some(npm.into()),
            ..Options::default()
        };
        let chosen = pick_manifest(&pack, "1.x", &options).unwrap();
        assert_eq!(chosen["version"], expected);
    }
}

fn deprecated(m: &Value) -> bool {
    truthy(&m["deprecated"])
}

// Bracket lookup coerces a singleton array to its sole string, even
// when nested. Only unwrap for property access, never to turn an array
// into a valid operand of semver.satisfies.
fn tag_key(mut value: &Value) -> Option<&str> {
    while let Value::Array(items) = value {
        let [item] = items.as_slice() else {
            return None;
        };
        value = item;
    }
    value.as_str()
}

fn js_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(n) => ryu_js::Buffer::new()
            .format_finite(n.as_f64().unwrap())
            .to_owned(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    js_text(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        other => other.to_string(),
    }
}

fn package_label(pack: &Value) -> std::borrow::Cow<'_, str> {
    match pack.get("name") {
        None => "undefined".into(),
        Some(Value::String(s)) => s.as_str().into(),
        Some(value) => js_text(value).into(),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::String(s) => !s.is_empty(),
        Value::Bool(b) => *b,
        // npm tests the JSON value for JavaScript truthiness both when
        // preferring the default tag and when ranking range candidates.
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(_) | Value::Object(_) => true,
        Value::Null => false,
    }
}
const LOOSE: ParseOptions = ParseOptions {
    loose: true,
    include_prerelease: false,
};
// Object.keys on the original versions container, before filtering by
// range or publication date. Error diagnostics also list non-semver keys.
fn version_keys(versions: &Value) -> Vec<String> {
    match versions {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().cloned().collect();
            keys.sort_by_key(|k| {
                if k.starts_with('+') || (k.len() > 1 && k.starts_with('0')) {
                    u32::MAX
                } else {
                    k.parse::<u32>().unwrap_or(u32::MAX)
                }
            });
            keys
        }
        Value::Array(entries) => (0..entries.len()).map(|n| n.to_string()).collect(),
        // Object.keys also enumerates UTF-16 units of a malformed string.
        // Unlike npm, cap only this diagnostic preview to avoid allocating
        // a separate String for every byte of a large registry error body.
        Value::String(text) => text
            .encode_utf16()
            .take(4096)
            .enumerate()
            .map(|(i, _)| i.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

// npm-pick-manifest uses the same date suffix for ETARGET and E403.
// Keep the caller's millisecond value for valid dates: the Rust API
// has no Node locale or time-zone information for toLocaleString().
fn cutoff_suffix(before: Option<i64>) -> String {
    match before {
        None => String::new(),
        Some(t) if t.unsigned_abs() > TIME_CLIP => " with a date before Invalid Date".into(),
        Some(t) => format!(" with a date before {t}"),
    }
}

fn pick(pack: &Value, wanted: &str, o: &Options) -> Result<(String, Value), Error> {
    let name = pack["name"].as_str();
    let label = package_label(pack);
    let empty = Map::new();
    let versions = pack["versions"].as_object().unwrap_or(&empty);
    let restricted = pack["policyRestrictions"]["versions"]
        .as_object()
        .unwrap_or(&empty);
    let staged = if o.include_staged {
        pack["stagedVersions"]["versions"]
            .as_object()
            .unwrap_or(&empty)
    } else {
        &empty
    };
    let error = |code, message| Error {
        code,
        message,
        wanted: wanted.into(),
        versions: version_keys(&pack["versions"]),
        avoid: o.avoid.clone(),
    };
    let resolve_selector = |selector: &str| {
        // npa's Result calls setName for truthy values before parsing
        // the selector. Do not silently discard non-string names.
        if name.is_none() && truthy(&pack["name"]) {
            let raw = format!("{label}@{selector}");
            return Err(error(
                "EINVALIDPACKAGENAME",
                format!(
                    r#"Invalid package name "{label}" of package "{raw}": name must be a string."#
                ),
            ));
        }
        resolve(name, selector, Path::new(".")).map_err(|e| error(e.code, e.message))
    };
    let unsupported = || {
        error(
            "EINVALIDSPEC",
            "Only tag, version, and range are supported".into(),
        )
    };
    let spec = resolve_selector(if wanted.is_empty() {
        &o.default_tag
    } else {
        wanted
    })?;
    // npm's isBefore skips the cutoff for missing or empty release dates.
    // A nonempty invalid date still fails Date.parse(date) <= Infinity
    // when there is no cutoff. A configured cutoff includes its exact ms.
    // ECMAScript TimeClip invalidates dates beyond 100 million days.
    // Undated versions still bypass that comparison in isBefore.
    let invalid_cutoff = o.before.is_some_and(|ms| ms.unsigned_abs() > TIME_CLIP);
    let before = |v: &str| {
        let date = &pack["time"][v];
        if !truthy(date) {
            return true;
        }
        if invalid_cutoff {
            return false;
        }
        let parsed = match date {
            Value::String(text) => publication_time(text),
            other => publication_time(&js_text(other)),
        };
        parsed.is_some_and(|ms| o.before.is_none_or(|limit| ms <= limit))
    };
    let avoid = o.avoid.as_deref().filter(|s| !s.is_empty()).and_then(|s| {
        Range::parse_with(
            s,
            ParseOptions {
                include_prerelease: true,
                ..LOOSE
            },
        )
        .ok()
    });
    let avoided = |v: &str| {
        avoid
            .as_ref()
            .is_some_and(|r| SemVer::parse_with(v, LOOSE).is_ok_and(|v| r.test(&v)))
    };
    let tags = &pack["dist-tags"];
    let target_error = || {
        let suffix = cutoff_suffix(o.before);
        error(
            "ETARGET",
            format!("No matching version found for {label}@{wanted}{suffix}."),
        )
    };
    // avoidStrict checks the result of a loose selection, including any
    // pre-existing truthy marker. The default tag shortcut skips decoration
    // but still participates in this outer check.
    let finish = |listing: String, manifest: &Value, decorate: bool| {
        let version = manifest["version"].as_str();
        let flagged = decorate && version.is_some_and(avoided);
        let replace = o.avoid_strict && (flagged || truthy(&manifest["_shouldAvoid"]));
        if !replace {
            let mut result = manifest.clone();
            if flagged {
                result["_shouldAvoid"] = true.into();
            }
            return Ok((listing, result));
        }
        let v = version.ok_or_else(target_error)?;
        // Strict selection discards the initial record. Borrow its version
        // instead of copying the entire manifest before trying alternatives.
        let loose = Options {
            avoid_strict: false,
            ..o.clone()
        };
        let caret = format!("^{v}");
        for (major, target) in [(false, caret.as_str()), (true, "*")] {
            let (key, mut next) = pick(pack, target, &loose)?;
            if !truthy(&next["_shouldAvoid"]) {
                next["_outsideDependencyRange"] = true.into();
                next["_isSemVerMajor"] = major.into();
                return Ok((key, next));
            }
        }
        Err(error(
            "ETARGET",
            format!("No avoidable versions for {label}"),
        ))
    };
    let mut request = std::borrow::Cow::Borrowed(wanted);
    let mut exact = None;
    match spec.kind {
        Kind::Tag if !wanted.is_empty() => {
            let Some(v) = tag_key(&tags[wanted]) else {
                return Err(target_error());
            };
            if before(v) {
                exact = Some(v.to_owned());
            } else {
                // The recursive selector goes through npm-package-arg
                // before any history filtering or SemVer comparisons.
                let fallback = format!("<={v}");
                if resolve_selector(&fallback)?.kind != Kind::Range {
                    return Err(unsupported());
                }
                request = fallback.into();
            }
        }
        Kind::Version if !wanted.is_empty() => {
            // npm cleans the selector before SemVer enforces its length limit.
            let selector = spec.fetch_spec.as_deref().unwrap_or(wanted);
            exact = Some(
                SemVer::parse_with(selector, LOOSE)
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            )
        }
        Kind::Tag | Kind::Version => request = "*".into(),
        Kind::Range => {}
        _ => return Err(unsupported()),
    }
    let selected = if let Some(v) = exact {
        [versions, staged, restricted]
            .into_iter()
            .filter_map(|map| map.get(&v))
            .find(|entry| entry.is_object())
            .filter(|_| before(&v))
            .map(|entry| (v, entry))
    } else {
        // A wildcard may select even a prerelease default without a
        // range test. Build the range only if that shortcut fails.
        let range = std::cell::LazyCell::new(|| Range::parse_with(&request, LOOSE).ok());
        let mut last_engine = None;
        let fits_default = |v: &str| {
            if request == "*" {
                return !avoided(v);
            }
            SemVer::parse_with(v, LOOSE).is_ok_and(|version| {
                range.as_ref().is_some_and(|r| r.test(&version))
                    && !avoid.as_ref().is_some_and(|r| r.test(&version))
            })
        };
        let default = &tags[&o.default_tag];
        let preferred = if request == "*" && avoid.is_none() {
            tag_key(default)
        } else {
            default.as_str()
        };
        if let Some(v) = preferred
            && !v.is_empty()
            && !restricted.get(v).is_some_and(truthy)
            && fits_default(v)
            && let Some(m) = versions.get(v)
            && m.is_object()
            && before(v)
            && engine_ok(m, o, &mut last_engine)
            && !deprecated(m)
            && !staged.get(v).is_some_and(truthy)
        {
            return finish(v.to_string(), m, false);
        }
        let mut entries = versions
            .iter()
            .chain(staged)
            .chain(restricted)
            .filter(|(v, _)| before(v))
            .peekable();
        if entries.peek().is_none() {
            // Object.entries visits array and string indexes. Check the
            // entire history independently of the diagnostic preview.
            let visible_index = |value: &Value| match value {
                Value::Array(list) => (0..list.len()).any(|i| before(&i.to_string())),
                Value::String(text) => text
                    .encode_utf16()
                    .enumerate()
                    .any(|(i, _)| before(&i.to_string())),
                _ => false,
            };
            if visible_index(&pack["versions"])
                || visible_index(&pack["policyRestrictions"]["versions"])
                || o.include_staged && visible_index(&pack["stagedVersions"]["versions"])
            {
                return Err(target_error());
            }
            let mut err = error("ENOVERSIONS", format!("No versions available for {label}"));
            // A post-cutoff tag re-enters pickManifest with its upper bound.
            // ENOVERSIONS escapes that inner call, whereas ETARGET belongs
            // to the outer wrapper and still reports the original selector.
            if let std::borrow::Cow::Owned(fallback) = &request {
                err.wanted.clone_from(fallback);
            }
            return Err(err);
        }
        let range = range.as_ref().ok_or_else(target_error)?;
        // npm's stable descending sort takes the first best entry. Select
        // it directly, keeping the original listing key even across ties.
        entries
            .filter_map(|(key, manifest)| {
                let version = SemVer::parse_with(key, LOOSE).ok()?;
                if !manifest.is_object() || !range.test(&version) {
                    return None;
                }
                let engine = engine_ok(manifest, o, &mut last_engine);
                let fresh = !deprecated(manifest);
                let rank = (
                    !avoid.as_ref().is_some_and(|r| r.test(&version)),
                    !restricted.get(key).is_some_and(truthy),
                    !staged.get(key).is_some_and(truthy),
                    fresh && engine,
                    engine,
                    fresh,
                );
                Some((rank, version, key, manifest))
            })
            .min_by(|a, b| {
                // semver.rcompare stops at the first differently spelled
                // prerelease number, including ties after Number conversion.
                b.0.cmp(&a.0)
                    .then_with(|| b.1.compare_main(&a.1))
                    .then_with(|| b.1.compare_pre(&a.1))
            })
            .map(|(_, _, key, manifest)| (key.clone(), manifest))
    };
    let (listing, manifest) = selected.ok_or_else(target_error)?;
    finish(listing, manifest, true)
}
pub fn pick_manifest(packument: &Value, wanted: &str, options: &Options) -> Result<Value, Error> {
    pick_manifest_with_key(packument, wanted, options).map(|(_, value)| value)
}

/// Retain the exact version-map key separately from the manifest's own version.
/// A package's declared identity must not determine which listing was chosen.
pub fn pick_manifest_with_key(
    packument: &Value,
    wanted: &str,
    options: &Options,
) -> Result<(String, Value), Error> {
    let (key, mut picked) = pick(packument, wanted, options)?;
    let error = |code, message| Error {
        code,
        message,
        wanted: wanted.into(),
        versions: version_keys(&packument["versions"]),
        avoid: options.avoid.clone(),
    };
    // npm-normalize-package-bin reduces an array through path.basename
    // before normalizing the object. Only the selected version is checked.
    if let Some(invalid) = picked["bin"]
        .as_array()
        .and_then(|items| items.iter().find(|item| !item.is_string()))
    {
        let received = match invalid {
            Value::Null => "null".to_owned(),
            Value::Bool(b) => format!("type boolean ({b})"),
            Value::Number(n) => {
                // Node's argument diagnostics preserve negative zero,
                // unlike interpolation of a policy message or date.
                let value = n.as_f64().unwrap();
                if value == 0.0 && value.is_sign_negative() {
                    "type number (-0)".to_owned()
                } else {
                    format!("type number ({})", js_text(invalid))
                }
            }
            Value::Array(_) => "an instance of Array".to_owned(),
            Value::Object(_) => "an instance of Object".to_owned(),
            Value::String(_) => unreachable!(),
        };
        return Err(error(
            "ERR_INVALID_ARG_TYPE",
            format!(r#"The "path" argument must be of type string. Received {received}"#),
        ));
    }
    modpkg_npm_normalize_package_bin::normalize(&mut picked);
    let policy = &packument["policyRestrictions"];
    // npm looks up restricted[picked.version], independently of the
    // registry listing key. Missing and null use distinct property names.
    let forbidden = policy["versions"].as_object().is_some_and(|restricted| {
        let entry = match picked.get("version") {
            Some(Value::String(version)) => restricted.get(version),
            Some(other) => restricted.get(&js_text(other)),
            None => restricted.get("undefined"),
        };
        entry.is_some_and(truthy)
    });
    if forbidden {
        let name = package_label(packument);
        let message = policy
            .get("message")
            .map(js_text)
            .unwrap_or_else(|| "undefined".into());
        let suffix = cutoff_suffix(options.before);
        return Err(error(
            "E403",
            format!(
                "Could not download {name}@{wanted}{suffix} due to policy violations:\n{message}"
            ),
        ));
    }
    Ok((key, picked))
}
