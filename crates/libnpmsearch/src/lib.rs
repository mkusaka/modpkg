//! Rust port of npm/cli workspaces/libnpmsearch/lib/index.js.
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use modpkg_config::Config;
use modpkg_npm_registry_fetch::endpoint;
use serde_json::Value;
use url::{Url, form_urlencoded};

#[derive(Debug)]
pub struct Options {
    pub limit: usize,
    pub from: usize,
    pub quality: f64,
    pub popularity: f64,
    pub maintenance: f64,
    pub detailed: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            limit: 20,
            from: 0,
            quality: 0.65,
            popularity: 0.98,
            maintenance: 0.5,
            detailed: false,
        }
    }
}
impl Options {
    /// Nested --searchopts only affects search parameters. Registry and
    /// credential choices remain under the control of the caller.
    pub fn parse(query: &str) -> Result<Self, String> {
        let mut options = Self::default();
        let mut sort = None;
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let weight = || {
                value
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or("EUSAGE: invalid search weight")
            };
            match key.as_ref() {
                "quality" => options.quality = weight()?,
                "maintenance" => options.maintenance = weight()?,
                "popularity" => options.popularity = weight()?,
                "limit" => {
                    options.limit = value.parse().map_err(|_| "EUSAGE: invalid search limit")?
                }
                "from" => {
                    options.from = value.parse().map_err(|_| "EUSAGE: invalid search offset")?
                }
                "detailed" => options.detailed = matches!(value.as_ref(), "true" | "1"),
                "sortBy" => sort = Some(value),
                _ => {}
            }
        }
        let weights = match sort.as_deref() {
            Some("optimal") => Some((0.65, 0.98, 0.5)),
            Some("quality") => Some((1., 0., 0.)),
            Some("popularity") => Some((0., 1., 0.)),
            Some("maintenance") => Some((0., 0., 1.)),
            _ => None,
        };
        if let Some(values) = weights {
            (options.quality, options.popularity, options.maintenance) = values;
        }
        Ok(options)
    }
}
pub fn search_url(registry: &str, terms: &[String], options: &Options) -> Result<Url, String> {
    let mut url = endpoint(registry, "-/v1/search")?;
    url.query_pairs_mut().extend_pairs([
        ("text", terms.join(" ")),
        ("size", options.limit.to_string()),
        ("from", options.from.to_string()),
        ("quality", options.quality.to_string()),
        ("popularity", options.popularity.to_string()),
        ("maintenance", options.maintenance.to_string()),
    ]);
    Ok(url)
}
// libnpmsearch converts truthy package dates to Date objects before
// choosing detailed or package-only output. Date-only ISO values use UTC.
fn search_date(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::String(s) if s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' => {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|date| date.and_utc())
        }
        Value::String(s) => {
            if let Ok(date) = DateTime::parse_from_rfc3339(s) {
                return Some(date.to_utc());
            }
            let compact = |zone: &[u8]| {
                zone.len() == 5
                    && matches!(zone[0], b'+' | b'-')
                    && zone[1..].iter().all(u8::is_ascii_digit)
            };
            let zone = s.split_ascii_whitespace().next_back()?;
            let date = if zone != s
                && (compact(zone.as_bytes())
                    || [
                        "UT", "UTC", "GMT", "EST", "EDT", "CST", "CDT", "MST", "MDT", "PST", "PDT",
                    ]
                    .iter()
                    .any(|name| zone.eq_ignore_ascii_case(name)))
            {
                DateTime::parse_from_rfc2822(s)
            } else if s
                .as_bytes()
                .get(s.len().checked_sub(5)?..)
                .is_some_and(compact)
            {
                DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z")
            } else {
                return None;
            }
            .ok()?;
            // Chrono's leap-second representation is not a JavaScript
            // timestamp. Never introduce a second 60 through these parsers.
            (date.timestamp_subsec_nanos() < 1_000_000_000).then(|| date.to_utc())
        }
        Value::Number(n) => {
            let millis = n.as_f64()?;
            if millis == 0.0 {
                return None;
            }
            DateTime::from_timestamp_millis(millis.trunc() as i64)
        }
        _ => None,
    }
}

fn results(
    mut response: Value,
    detailed: bool,
) -> Result<impl Iterator<Item = Result<Value, String>>, String> {
    let Value::Array(objects) = response
        .get_mut("objects")
        .ok_or("invalid search results")?
        .take()
    else {
        return Err("invalid search results".into());
    };
    Ok(objects.into_iter().map(move |mut obj| {
        let pkg = obj
            .get_mut("package")
            .filter(|p| p.is_object())
            .ok_or("missing search package")?;
        if let Some(parsed) = search_date(&pkg["date"]) {
            pkg["date"] = parsed.to_rfc3339_opts(SecondsFormat::Millis, true).into();
        }
        Ok(if detailed { obj } else { pkg.take() })
    }))
}
pub fn search(cfg: &Config, terms: &[String], options: &Options) -> Result<Vec<Value>, String> {
    search_stream(cfg, terms, options)?.collect()
}

/// Iterator counterpart of libnpmsearch.search.stream. The registry transport
/// buffers JSON. Projection and per-package validation happen on demand.
pub fn search_stream(
    cfg: &Config,
    terms: &[String],
    options: &Options,
) -> Result<impl Iterator<Item = Result<Value, String>> + use<>, String> {
    let url = search_url(
        cfg.get("registry").ok_or("Invalid registry")?,
        terms,
        options,
    )?;
    results(
        modpkg_npm_registry_fetch::metadata::search(&url, cfg)?,
        options.detailed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn all_results_and_detailed_format() {
        let data = json!({"objects":[
            {"package":{"name":"cool","version":"1.0.0","date":"2024-01-01T01:00:00+03:00"},"score":{"final":0.8}},
            {"package":{"name":"foo","version":"2.0.0"}}
        ]});
        let packages = results(data.clone(), false)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(packages[0]["date"], "2023-12-31T22:00:00.000Z");
        assert_eq!(packages[1]["name"], "foo");
        let detail = results(data, true)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(detail[0]["score"]["final"], 0.8);
        assert_eq!(detail[0]["package"], packages[0]);
    }

    #[test]
    fn added_explicit_zones_never_emit_chrono_only_timestamps() {
        for input in [
            "Thu, 31 Dec 2026 07:12:34 A",
            "Thu, 31 Dec 2026 23:59:60 GMT",
            "2026-12-31T23:59:60+0900",
            "2026-12-31T07:12:34+09",
            "2026-12-31T07:12:34+0899",
        ] {
            assert!(search_date(&json!(input)).is_none(), "{input}");
        }
    }

    #[test]
    fn date_projection_matches_truthy_js_dates_in_both_shapes() {
        let records = json!({"objects":[
            {"package":{"date":"2024-02-29"}},
            {"package":{"date":1704067200123_i64}},
            {"package":{"date":-1.75}},
            {"package":{"date":0}},
            {"package":{"date":null}},
            {"package":{}},
            {"package":{"date":"Thu, 31 Dec 2026 07:12:34 GMT"}},
            {"package":{"date":"2026-12-31T16:12:34+0900"}},
            {"package":{"date":"2026-12-30T23:12:34.125-0800"}},
            {"package":{"date":"2026-12-31T07:12:34Z"}}
        ]});
        for detailed in [false, true] {
            let packages = results(records.clone(), detailed)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    if detailed {
                        entry["package"].clone()
                    } else {
                        entry
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(packages[0]["date"], "2024-02-29T00:00:00.000Z");
            assert_eq!(packages[1]["date"], "2024-01-01T00:00:00.123Z");
            assert_eq!(packages[2]["date"], "1969-12-31T23:59:59.999Z");
            assert_eq!(packages[3]["date"], 0);
            assert_eq!(packages[4], json!({"date":null}));
            assert!(packages[5].get("date").is_none());
            // libnpmsearch@10.0.0 normalizes these explicit-zone strings
            // with new Date regardless of which result shape is selected.
            for (index, expected) in [
                (6, "2026-12-31T07:12:34.000Z"),
                (7, "2026-12-31T07:12:34.000Z"),
                (8, "2026-12-31T07:12:34.125Z"),
                (9, "2026-12-31T07:12:34.000Z"),
            ] {
                assert_eq!(packages[index]["date"], expected);
            }
        }
    }
}
