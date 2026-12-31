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

fn iso_calendar(s: &str) -> bool {
    matches!(s.len(), 4 | 7 | 10)
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

// Date's time range extends beyond chrono's calendar. As in registry
// selection, parse an equivalent Gregorian year, then apply TimeClip to
// the final instant after accounting for the requested zone.
fn expanded_year(s: &str) -> Option<i64> {
    let (year, tail) = s.split_at_checked(7)?;
    if year == "-000000"
        || !year[1..].bytes().all(|b| b.is_ascii_digit())
        || !matches!(tail, "" | "Z" | "z") && !tail.starts_with(['-', 'T', 't'])
    {
        return None;
    }
    let year = year.parse::<i64>().ok()?;
    let equivalent = 2000 + year.rem_euclid(400);
    let cycles = (year - equivalent) / 400;
    let ms = timestamp(&format!("{equivalent}{tail}"))? + cycles * 146_097 * 86_400_000;
    (ms.unsigned_abs() <= 8_640_000_000_000_000).then_some(ms)
}

// V8 also accepts a calendar date and clock separated by a space.
// Only translate explicit time zones, keeping host-local dates out of
// registry cutoffs. A T-separated ISO clock cannot use these zone names.
fn clock_field(s: &str) -> bool {
    (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

// Legacy clocks can use unpadded fields and an explicit half-day marker.
// Convert just the clock before applying the existing ISO calendar checks.
fn legacy_clock(clock: &str, half_day: Option<u8>) -> Option<String> {
    let (hour, tail) = clock.split_once(':')?;
    let (minute, tail) = tail.split_at(tail.find(':').unwrap_or(tail.len()));
    if !clock_field(hour) || !clock_field(minute) {
        return None;
    }
    let mut hour = hour.parse::<u8>().ok()?;
    if let Some(offset) = half_day {
        if hour > 12 {
            return None;
        }
        hour = hour % 12 + offset;
    }
    let Some(rest) = tail.strip_prefix(':') else {
        return Some(format!("{hour:02}:{minute:0>2}"));
    };
    let (second, fraction) = rest.split_at(rest.find('.').unwrap_or(rest.len()));
    if !clock_field(second) {
        return None;
    }
    // Legacy clocks truncate milliseconds before checking 24:00.
    if let Some(digits) = fraction.strip_prefix('.')
        && (digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let fraction = &fraction[..fraction.len().min(4)];
    Some(format!("{hour:02}:{minute:0>2}:{second:0>2}{fraction}"))
}

fn without_zone_label(time: &str) -> Option<&str> {
    let Some((stamp, labels)) = time.split_once('(') else {
        return Some(time);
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

fn spaced_clock(date: &str, time: &str) -> Option<i64> {
    let time = without_zone_label(time.trim_start_matches(',').trim_ascii())?;
    let end = time.find(|c: char| !c.is_ascii_digit() && !matches!(c, ':' | '.'))?;
    let (clock, suffix) = time.split_at(end);
    // A named zone alone means midnight. A bare numeric offset still
    // requires a clock (2024/05/01 +0400 is not a JavaScript date).
    let clock = if clock.is_empty() {
        if suffix.starts_with(['+', '-']) {
            return None;
        }
        "00:00"
    } else {
        clock
    };
    let mut zone = suffix.trim_ascii_start();
    let separated = end == 0 || zone.len() < suffix.len();
    let mut half_day = None;
    if end != 0 && separated {
        while let Some((marker, rest)) = zone.split_at_checked(2) {
            if !rest.starts_with(['+', '-']) && rest.trim_ascii_start().len() == rest.len() {
                break;
            }
            half_day = Some(if marker.eq_ignore_ascii_case("AM") {
                0
            } else if marker.eq_ignore_ascii_case("PM") {
                12
            } else {
                break;
            });
            zone = rest.trim_ascii_start();
        }
    }
    let normalized;
    let clock = if half_day.is_none() && clock.len() == 5 && clock.as_bytes()[2] == b':' {
        clock
    } else {
        normalized = legacy_clock(clock, half_day)?;
        normalized.as_str()
    };
    if separated
        && let Some((name, offset)) = zone.split_at_checked(3)
        && (name.eq_ignore_ascii_case("GMT") || name.eq_ignore_ascii_case("UTC"))
    {
        // V8 allows a space between GMT/UTC and its signed offset.
        let offset = offset.trim_ascii_start();
        zone = if offset.is_empty() { "Z" } else { offset };
        if !offset.is_empty() && !offset.starts_with(['+', '-']) {
            return None;
        }
    }
    // Date.parse treats the US legacy zone names as fixed offsets, even
    // outside their daylight-saving season. Apply them only to spaced
    // clocks and date-only inputs, never to ISO T timestamps.
    if separated && matches!(zone.len(), 2 | 3) {
        for (name, hours) in [
            ("UT", 0),
            ("EDT", 4),
            ("EST", 5),
            ("CDT", 5),
            ("CST", 6),
            ("MDT", 6),
            ("MST", 7),
            ("PDT", 7),
            ("PST", 8),
        ] {
            if zone.eq_ignore_ascii_case(name) {
                return timestamp(&format!("{date}T{clock}Z"))?.checked_add(hours * 3_600_000);
            }
        }
    }
    if zone.eq_ignore_ascii_case("Z") {
        return timestamp(&format!("{date}T{clock}Z"));
    }
    // As in the registry time parser, legacy offsets may omit a leading
    // zero or the minute component. The ISO parser still requires both.
    let (sign, digits) = zone.split_at_checked(1)?;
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
    timestamp(&format!("{date}T{clock}{sign}{hours:0>2}:{minutes:0>2}"))
}

// Date.toString writes a numeric GMT offset followed by an optional
// local zone label. The offset fixes the instant even if the weekday
// label is stale. Accommodate the legacy year forms emitted in metadata.
fn date_string(s: &str) -> Option<i64> {
    let normalized;
    let s = if s.contains(['\t', '\r', '\n']) {
        normalized = s.replace(['\t', '\r', '\n'], " ");
        normalized.as_str()
    } else {
        s
    };
    let (name, rest) = s.split_once([' ', ',']).unwrap_or_default();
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
        if s[name.len()..].starts_with(',')
            && let Ok(date) = DateTime::parse_from_rfc2822(rest.trim_ascii_start())
        {
            let valid = date.timestamp_subsec_nanos() < 1_000_000_000;
            return valid.then(|| date.timestamp_millis());
        }
        rest
    } else {
        s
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
    let (third, rest) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit())?);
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
    spaced_clock(&date.to_string(), rest)
}

// As in packument selection, accept one-digit month and day fields
// with an explicit zone. Keep ISO timestamps with T on the strict path.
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

pub fn timestamp(s: &str) -> Option<i64> {
    // Date-only Z forms use the legacy parser, which accepts padding.
    // Preserve the original input for strict ISO timestamps with a T.
    let named = s.trim_ascii();
    let s = if named.len() != s.len()
        && named.ends_with(['Z', 'z'])
        && !named.contains(['T', 't'])
    {
        named
    } else {
        s
    };
    // With a terminal Z and no other fields, V8 treats years 0..99
    // as legacy numbers. Bare ISO years without Z retain their year.
    if matches!(s.len(), 5 | 8)
        && let Some(year) = s.strip_suffix(['Z', 'z'])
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
        && let Some(ms) = date_string(named)
    {
        return Some(ms);
    }
    if s.starts_with(['+', '-']) {
        return expanded_year(s);
    }
    if let Some(day) = legacy_day(named) {
        return timestamp(&day);
    }
    if let Some((date, time)) = named.split_at_checked(10)
        && time.starts_with(|c: char| c == ',' || c.is_ascii_whitespace())
        && iso_calendar(date)
        && !date.starts_with("00")
    {
        return spaced_clock(date, time);
    }
    // V8 treats a trailing Z on a date without a clock as UTC.
    // Avoid the legacy two-digit year rules for 0000 through 0099.
    let s = s
        .strip_suffix(['Z', 'z'])
        .filter(|date| !date.starts_with("00") && iso_calendar(date))
        .unwrap_or(s);
    // Date.parse fills omitted ISO date components even before a clock.
    // Only expand the date portion, keeping the ordinary zone validation.
    let expanded;
    let split = s
        .find(['T', 't'])
        .filter(|&i| matches!(i, 4 | 7) && iso_calendar(&s[..i]));
    let s = if let Some(index) = split {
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
    if let Ok(day) = NaiveDate::parse_from_str(&date, "%Y-%m-%d") {
        return Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    }

    // Date accepts calendar days through 31 even in shorter months.
    // Revalidate the clock and offset on day 28 before rolling forward.
    let (day, clock) = s.split_at_checked(10)?;
    if !iso_calendar(day) || !clock.is_empty() && !clock.starts_with(['T', 't']) {
        return None;
    }
    let extra = match &day[8..] {
        "29" => 1,
        "30" => 2,
        "31" => 3,
        _ => return None,
    };
    timestamp(&format!("{}28{clock}", &day[..8]))?.checked_add(extra * 86_400_000)
}

// npm/cli 7acc3775 workspaces/config/test/parse-field.js "date is parsed":
// before values are passed to new Date, including explicit UTC cutoffs.
#[test]
fn before_accepts_date_only_utc_and_short_month_rollovers() {
    for (raw, expected) in [
        ("2024Z", "2024-01-01"),
        ("2024-02z", "2024-02-01"),
        ("2024-02-29Z", "2024-02-29"),
        ("2024-02-30", "2024-03-01"),
        ("2024-02-31Z", "2024-03-02"),
        ("2023-02-29T24:00Z", "2023-03-02"),
        ("2024-04-31T10:02:03+09:00", "2024-05-01T01:02:03Z"),
    ] {
        assert_eq!(timestamp(raw), Some(timestamp(expected).unwrap()), "{raw}");
    }
    for raw in ["2024-04-32T10:02Z", "2024-13-31", "2024-02-31T12:01:60Z"] {
        assert_eq!(timestamp(raw), None, "{raw}");
    }
}

// npm/cli 7acc3775 workspaces/config/test/parse-field.js "date is parsed",
// extended to explicitly zoned, space-separated before values.
#[test]
fn before_accepts_spaced_clocks_with_explicit_zones() {
    for (raw, expected) in [
        ("2024-05-01 01:02Z", "2024-05-01T01:02Z"),
        ("2024-05-01 01:02+0900", "2024-04-30T16:02Z"),
        ("2024-05-01 01:02:03.456 -0330", "2024-05-01T04:32:03.456Z"),
        ("2024-05-01 01:02 utc", "2024-05-01T01:02Z"),
        ("2024-05-01 01:02 UT", "2024-05-01T01:02Z"),
        ("2024-05-01 01:02 pm EST", "2024-05-01T18:02Z"),
        ("2024-05-01 1:02 PM GMT+0300", "2024-05-01T10:02Z"),
        ("2024-05-01 12:01 AM GMT", "2024-05-01T00:01Z"),
        ("2024-05-01 1:2:3 PST", "2024-05-01T09:02:03Z"),
        ("2024-05-01 12:30 AM+0300", "2024-04-30T21:30Z"),
        ("2024-05-01 24:00:00.0001Z", "2024-05-02T00:00Z"),
        ("2024-01-01 01:00 EDT", "2024-01-01T05:00Z"),
        ("2024-01-01 01:00 cdt", "2024-01-01T06:00Z"),
        ("2024-05-01 23:00 PST", "2024-05-02T07:00Z"),
        ("2024/05/01 MST", "2024-05-01T07:00Z"),
        ("2024-05-01 01:02 GMT+0300", "2024-04-30T22:02Z"),
        ("2024-05-01 01:02\nGMT+3", "2024-04-30T22:02Z"),
        ("2024-05-01 01:02+930", "2024-04-30T15:32Z"),
        ("2024/05/01 01:02 -3:4", "2024-05-01T04:06Z"),
        ("2024-05-01 UTC-8", "2024-05-01T08:00Z"),
        ("2024/05/01\t01:02Z", "2024-05-01T01:02Z"),
        ("2024-02-30 24:00+01:00", "2024-03-01T23:00Z"),
        ("2024/05/01 01:02+0900", "2024-04-30T16:02Z"),
        ("2024/05/01Z", "2024-05-01"),
        ("2024/2/31Z", "2024-03-02"),
        ("2024/2/29 1:02 PM UTC", "2024-02-29T13:02Z"),
        ("2024-02-3 01:02 +04:00", "2024-02-02T21:02Z"),
        (" 2024-2-3Z ", "2024-02-03"),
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
        (" 2024/05/01Z ", "2024-05-01"),
        (" 2024/05/01 01:02 UTC ", "2024-05-01T01:02Z"),
        ("2024/02/30 UTC", "2024-03-01"),
        ("2024-05-01 GMT+0300", "2024-04-30T21:00Z"),
        ("2024-05-01 UTC-03:30", "2024-05-01T03:30Z"),
    ] {
        assert_eq!(timestamp(raw), Some(timestamp(expected).unwrap()), "{raw}");
    }
    for raw in [
        "2024-05-01 01:02GMT",
        "2024-05-01T01:02+3",
        "2024-05-01 01:02 -3:60",
        "2024-05-01 01:02 +12345",
        "2024-05-01 01:02PST",
        "2024-05-01 01:02PM GMT",
        "2024-05-01 13:00 PM UTC",
        "2024-05-01 12:01:00.000.2Z",
        "2024-05-01T01:02 PST",
        "2024-05-01T01:02Z (UTC)",
        "2024-05-01 01:02 CET",
        "2024-05-01 01:02 UTCZ",
        "2024-05-01 24:00:01Z",
        "2024-02-30T24:00 +01:00",
        "2024/05/01T01:02:03Z",
        "2024/05/01 +0400",
        "2024/13/01 UTC",
        "31/12/2024 UTC",
        "31/12/99Z",
        "99-12-31T00:00Z",
        "1/2/2024T01:02Z",
        "2024-2-3T01:02Z",
        "2024/2/3T01:02Z",
        "2024/2/32Z",
    ] {
        assert_eq!(timestamp(raw), None, "{raw}");
    }
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js uses new Date;
// Date.toString round trips must not depend on the host's local zone.
#[test]
fn before_reads_the_numeric_offset_from_date_strings() {
    let ms = timestamp("2024-01-01T01:02:03Z").unwrap();
    for raw in [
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
        "2024-01-01,10:02:03 GMT+0900",
        "Jan,1,2024,10:02:03 GMT+0900",
        "2024-01-01 10:02:03 GMT  +09:00",
        "Dec 31, 2023 17:02:03 PST",
        "Mon Jan 1 2024 01:02:03 UTC",
        "Mon Jan  1 2024 01:02:03 UTC",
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
        "Sun Jan 01 2024 10:02:03 GMT+0900",
    ] {
        assert_eq!(timestamp(raw), Some(ms), "{raw}");
    }
    assert_eq!(timestamp("Jan 1 2024 01:02:03 JST"), None);
    assert_eq!(timestamp("2024-01-01 01:02:03 GMT (UTC) x"), None);
    assert_eq!(timestamp("2024-01-01T01:02:03Z(UTC)"), None);
    assert_eq!(timestamp("Jan 1 2024 +0100"), None);
    let midnight = timestamp("2024-01-01T00:00:00Z");
    assert_eq!(timestamp("January 1, 2024 UTC"), midnight);
    assert_eq!(timestamp("1 January 2024 GMT"), midnight);
    assert_eq!(timestamp("Mon Jan  1 2024 GMT"), midnight);
    for raw in [
        "Jan 1 2024Z",
        "01-Jan-2024Z",
        "Jan-01-2024UTC",
        "2024-Jan-1z",
        "1 Jan 2024GMT",
        "1 Jan 2024z (UTC)",
    ] {
        assert_eq!(timestamp(raw), midnight, "{raw}");
    }
    assert_eq!(timestamp("1 Jan 2024PST"), timestamp("2024-01-01T08:00:00Z"));
    assert_eq!(timestamp("Jan-01-2024+0500"), None);
    // Date.parse and new Date agree at the rolled-over publication boundary.
    for (raw, day) in [
        ("Feb 31, 2024 GMT", "2024-03-02"),
        ("2024-Feb-31Z", "2024-03-02"),
        ("31 February 2024 02:00:00 +0200", "2024-03-02"),
        ("Fri, 31 Feb 2024 00:00:00 GMT", "2024-03-02"),
        ("February 29 2023 10:00:00 GMT+1000", "2023-03-01"),
        ("31 Apr 2024Z", "2024-05-01"),
    ] {
        assert_eq!(timestamp(raw), timestamp(day), "{raw}");
    }
    assert_eq!(timestamp("32 April 2024Z"), None);
    assert_eq!(timestamp("Nov 00 2024 GMT"), None);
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
        assert_eq!(timestamp(raw), midnight, "{raw}");
    }
    assert_eq!(timestamp(" 2024-01-01T10:02:03+09:00 "), None);
    assert_eq!(timestamp("Mon Jan 01 2024 25:00:00 GMT+0900"), None);
    assert_eq!(timestamp("Mon Jan 32 2024 10:02:03 GMT-0800"), None);
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js uses new Date
// for the before field. Both TimeClip endpoints are inclusive.
#[test]
fn before_expanded_years_clip_after_applying_the_zone() {
    for (raw, ms) in [
        ("+010000", 253_402_300_800_000),
        ("0000Z", 946_684_800_000),
        (" 0001Z ", 978_307_200_000),
        (" 2024-01-01z\n", 1_704_067_200_000),
        (" 2024-02Z ", 1_706_745_600_000),
        ("+000012z", 1_007_164_800_000),
        ("0050Z", -631_152_000_000),
        ("+010000Z", 253_402_300_800_000),
        ("-000001z", -62_198_755_200_000),
        ("+010000-02-29T00:00Z", 253_407_398_400_000),
        ("+275760-09-13T01:00+01:00", 8_640_000_000_000_000),
        ("-271821-04-20T00:00Z", -8_640_000_000_000_000),
        ("+000000-01-01T00:00Z", -62_167_219_200_000),
    ] {
        assert_eq!(timestamp(raw), Some(ms), "{raw}");
    }
    for raw in [
        "+000013Z",
        "0031Z",
        "+275760-09-13T00:00:00.001Z",
        "-271821-04-19T23:59:59.999Z",
        "-000000-01-01T00:00Z",
    ] {
        assert_eq!(timestamp(raw), None, "{raw}");
    }
}

/// ECMAScript whitespace for npm config and nopt string trimming.
pub fn js_space(c: char) -> bool {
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

// JSON has no representation for non-finite numbers. Keep their sign for
// config get, but use JSON.stringify's null in both config list formats.
pub fn infinite_number(raw: &str) -> Option<&'static str> {
    let raw = raw.trim_matches(js_space);
    match raw {
        "Infinity" | "+Infinity" => Some("Infinity"),
        "-Infinity" => Some("-Infinity"),
        // JavaScript Number also accepts decimal overflow. Reject Rust's
        // inf shorthand and case-insensitive spellings.
        _ if raw.bytes().any(|c| c.is_ascii_digit())
            && raw.parse::<f64>().is_ok_and(f64::is_infinite) =>
        {
            Some(if raw.starts_with('-') {
                "-Infinity"
            } else {
                "Infinity"
            })
        }
        _ => None,
    }
}

/// Interpret npm's maxsockets Number before the local scheduler and HTTP
/// connection pool apply their independent limits. Keep the unrounded
/// setting for lifecycle scripts. Rust's saturating cast makes a negative
/// limit select the minimum and an overflowing value select the ceiling.
pub fn max_sockets(raw: &str) -> Option<usize> {
    if let Some(n) = number(raw) {
        return Some((n.as_f64()? as usize).max(1));
    }
    infinite_number(raw).map(|s| if s == "-Infinity" { 1 } else { usize::MAX })
}

// npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js,
// maxsockets has type Number, not a decimal integer string.
#[test]
fn socket_limits_accept_npm_numbers_before_local_bounds() {
    for (raw, limit) in [
        ("0x4", 4),
        ("1e1", 10),
        ("2.5", 2),
        ("-1", 1),
        ("0", 1),
        ("-Infinity", 1),
        ("+Infinity", usize::MAX),
        ("1e400", usize::MAX),
    ] {
        assert_eq!(max_sockets(raw), Some(limit), "{raw}");
    }
    assert_eq!(max_sockets("invalid"), None);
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
