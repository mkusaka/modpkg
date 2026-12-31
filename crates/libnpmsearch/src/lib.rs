//! Rust port of npm/cli workspaces/libnpmsearch/lib/index.js.
use chrono::{DateTime, Datelike, SecondsFormat};
use modpkg_config::Config;
use modpkg_npm_registry_fetch::endpoint;
use serde_json::Value;
use url::Url;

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
        Self::parse_with_limit(query, None)
    }

    /// The CLI's top-level searchlimit replaces nested opts.limit before
    /// libnpmsearch constructs the request, including an explicit zero.
    pub fn parse_with_limit(query: &str, limit: Option<usize>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut sort = None;
        let mut repeated_sort = false;
        let mut seen_detailed = false;
        let mut invalid_weight = false;
        for (key, value) in modpkg_config::search_pairs(query) {
            // searchStream assigns a recognized sort preset after
            // merging nested options. Only validate weights it will send.
            let mut weight = |slot: &mut f64| match value.parse::<f64>() {
                Ok(v) if v.is_finite() => *slot = v,
                _ => invalid_weight = true,
            };
            match key.as_ref() {
                "quality" => weight(&mut options.quality),
                "maintenance" => weight(&mut options.maintenance),
                "popularity" => weight(&mut options.popularity),
                "limit" if limit.is_none() => {
                    options.limit = value.parse().map_err(|_| "EUSAGE: invalid search limit")?
                }
                "from" => {
                    options.from = value.parse().map_err(|_| "EUSAGE: invalid search offset")?
                }
                // querystring.parse groups repetitions into arrays. Arrays
                // are truthy, but never equal a string in the sort switch.
                "detailed" => {
                    options.detailed = seen_detailed || !value.is_empty();
                    seen_detailed = true;
                }
                "sortBy" => repeated_sort |= sort.replace(value).is_some(),
                _ => {}
            }
        }
        if let Some(limit) = limit {
            options.limit = limit;
        }
        let weights = match sort.as_deref().filter(|_| !repeated_sort) {
            Some("optimal") => Some((0.65, 0.98, 0.5)),
            Some("quality") => Some((1., 0., 0.)),
            Some("popularity") => Some((0., 1., 0.)),
            Some("maintenance") => Some((0., 0., 1.)),
            _ => None,
        };
        if let Some(values) = weights {
            (options.quality, options.popularity, options.maintenance) = values;
        } else if invalid_weight {
            return Err("EUSAGE: invalid search weight".into());
        }
        Ok(options)
    }
}
pub fn search_url(registry: &str, terms: &[String], options: &Options) -> Result<Url, String> {
    let mut url = endpoint(registry, "-/v1/search")?;
    // npm-registry-fetch assigns numeric weights with URLSearchParams.set.
    let weight = |value: f64| ryu_js::Buffer::new().format(value).to_owned();
    url.query_pairs_mut().extend_pairs([
        ("text", terms.join(" ")),
        ("size", options.limit.to_string()),
        ("from", options.from.to_string()),
        ("quality", weight(options.quality)),
        ("popularity", weight(options.popularity)),
        ("maintenance", weight(options.maintenance)),
    ]);
    Ok(url)
}

// npm/cli 7acc3775 workspaces/libnpmsearch/lib/index.js converts truthy
// dates before projection. JSON.stringify emits null for an invalid Date.
fn search_date(value: &Value) -> Option<Value> {
    let millis = match value {
        Value::String(s) if !s.is_empty() => modpkg_config::typed_field::timestamp(s),
        Value::Number(n) => {
            let ms = n.as_f64()?;
            if ms == 0.0 {
                return None;
            }
            Some(ms.trunc() as i64)
        }
        Value::Bool(true) => Some(1),
        Value::Array(items) => array_date(items),
        Value::Object(_) => None,
        _ => return None,
    };
    Some(millis.and_then(date_iso).map_or(Value::Null, Value::String))
}

// Date first coerces an array to its comma-joined string. A numeric
// element supplies a year, not epoch milliseconds. Walk nested arrays
// iteratively to avoid recursing on registry input.
fn array_date(items: &[Value]) -> Option<i64> {
    let mut pending = vec![items.iter().enumerate()];
    let mut date = String::new();
    while let Some(iter) = pending.last_mut() {
        let Some((index, item)) = iter.next() else {
            pending.pop();
            continue;
        };
        if index > 0 {
            date.push(',');
        }
        match item {
            Value::Array(inner) => pending.push(inner.iter().enumerate()),
            Value::String(s) => date.push_str(s),
            Value::Number(n) => date.push_str(ryu_js::Buffer::new().format(n.as_f64()?)),
            Value::Null => {}
            _ => return None,
        }
    }
    modpkg_config::typed_field::timestamp(&date)
}

// TimeClip allows dates beyond chrono's calendar. The Gregorian calendar
// repeats every 400 years, so only the printed year needs adjustment.
fn date_iso(ms: i64) -> Option<String> {
    const CYCLE: i64 = 146_097 * 86_400_000;
    if ms.unsigned_abs() > 8_640_000_000_000_000 {
        return None;
    }
    if let Some(date) = DateTime::from_timestamp_millis(ms)
        && (0..=9999).contains(&date.year())
    {
        return Some(date.to_rfc3339_opts(SecondsFormat::Millis, true));
    }
    let date = DateTime::from_timestamp_millis(ms.rem_euclid(CYCLE))?;
    let year = i64::from(date.year()) + ms.div_euclid(CYCLE) * 400;
    let iso = date.to_rfc3339_opts(SecondsFormat::Millis, true);
    Some(format!("{year:+07}{}", &iso[4..]))
}

fn results(mut response: Value, detailed: bool) -> impl Iterator<Item = Result<Value, String>> {
    // npm-registry-fetch/lib/json-stream.js matches objects.* by depth.
    // Both keyed and indexed children stream in wire order. Null entries
    // are skipped before mapJSON reads the package.
    let objects = match response.get_mut("objects").map(Value::take) {
        Some(Value::Array(items)) => items,
        Some(Value::Object(items)) => items.into_iter().map(|(_, item)| item).collect(),
        // JSONStream emits no objects.* records for an absent, null
        // or scalar container. The transport still rejects invalid JSON.
        _ => Vec::new(),
    };
    let entries = objects.into_iter().filter(|item| !item.is_null());
    entries.map(move |mut obj| {
        let pkg = obj
            .get_mut("package")
            .ok_or("Cannot read properties of undefined (reading 'date')")?;
        if pkg.is_null() {
            return Err("Cannot read properties of null (reading 'date')".into());
        }
        // mapJSON reads .date on every non-null package. Scalars and
        // arrays have no date property and pass through unchanged.
        if let Some(date) = pkg.get_mut("date")
            && let Some(parsed) = search_date(date)
        {
            *date = parsed;
        }
        Ok(if detailed { obj } else { pkg.take() })
    })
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
    Ok(results(
        modpkg_npm_registry_fetch::metadata::search(&url, cfg)?,
        options.detailed,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    // npm/cli 7acc3775 workspaces/libnpmsearch/test/index.js
    // "accepts quality/maintenance/popularity options" with JS exponents.
    #[test]
    fn numeric_search_weights_use_javascript_number_strings() {
        let options = Options {
            quality: -0.0,
            popularity: 1e-7,
            maintenance: 1e21,
            ..Options::default()
        };
        let url = search_url("https://registry.test/", &["demo".into()], &options).unwrap();
        assert_eq!(
            url.query(),
            Some("text=demo&size=20&from=0&quality=0&popularity=1e-7&maintenance=1e%2B21")
        );
    }

    // npm/cli 7acc3775 workspaces/libnpmsearch/test/index.js "search.stream"
    // and "detailed format" with the JSONStream objects.* selector.
    #[test]
    fn stream_skips_null_children_and_keeps_keyed_response_order() {
        let first = json!({"package": {"name": "first"}});
        let last = json!({"package": {"name": "last"}});
        for objects in [
            json!([first, null, last]),
            json!({"z": first, "skip": null, "a": last}),
        ] {
            let data = json!({"objects": objects});
            let detail = results(data.clone(), true)
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(detail, [first.clone(), last.clone()]);
            let packages = results(data, false)
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(packages, [first["package"].clone(), last["package"].clone()]);
        }
    }

    // npm/cli 7acc3775 libnpmsearch search.stream maps only objects.*
    // records. A missing package fails when that record is encountered.
    #[test]
    fn unmatched_search_paths_are_empty_but_missing_package_dates_fail_lazily() {
        for detailed in [false, true] {
            for input in [
                json!({}),
                json!(null),
                json!([]),
                json!({"other":[{"package":{"name":"unrelated"}}]}),
                json!({"objects":null}),
                json!({"objects":true}),
                json!({"objects":"demo"}),
            ] {
                assert!(results(input, detailed).next().is_none());
            }
            for (last, ty) in [(json!({}), "undefined"), (json!({"package":null}), "null")] {
                let data = json!({"objects":[{"package":{"name":"demo"}},last]});
                let mut items = results(data, detailed);
                assert!(items.next().unwrap().is_ok());
                assert_eq!(
                    items.next().unwrap().unwrap_err(),
                    format!("Cannot read properties of {ty} (reading 'date')")
                );
            }
        }
    }

    // npm/cli 7acc3775 workspaces/libnpmsearch/lib/index.js mapJSON,
    // npm-registry-fetch/lib/json-stream.js skips only nullish results.
    #[test]
    fn search_preserves_non_null_packages_in_both_projections() {
        for value in [json!(false), json!(0), json!(""), json!("demo"), json!([1])] {
            let record = json!({"package":value,"score":1});
            let data = json!({"objects":[record]});
            let plain = results(data.clone(), false).next().unwrap().unwrap();
            let detailed = results(data, true).next().unwrap().unwrap();
            assert_eq!(plain, value);
            assert_eq!(detailed, record);
        }
    }

    #[test]
    fn all_results_and_detailed_format() {
        let data = json!({"objects":[
            {"package":{"name":"cool","version":"1.0.0","date":"2024-01-01T01:00:00+03:00"},"score":{"final":0.8}},
            {"package":{"name":"foo","version":"2.0.0"}}
        ]});
        let packages = results(data.clone(), false)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(packages[0]["date"], "2023-12-31T22:00:00.000Z");
        assert_eq!(packages[1]["name"], "foo");
        let detail = results(data, true)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(detail[0]["score"]["final"], 0.8);
        assert_eq!(detail[0]["package"], packages[0]);
    }

    // Extend workspaces/libnpmsearch/test/index.js "detailed format"
    // and "search.stream" with Date.prototype.toJSON boundary cases.
    #[test]
    fn date_projection_matches_truthy_js_dates_in_both_shapes() {
        let records = json!({"objects":[
            {"package":{"date":"2024-02-29"}},
            {"package":{"date":1704067200123_i64}},
            {"package":{"date":-1.75}},
            {"package":{"date":0}},
            {"package":{"date":null}},
            {"package":{}},
            {"package":{"date":"2024-02-31"}},
            {"package":{"date":"2024-01-01T01:02+0130"}},
            {"package":{"date":"2024-12-31T23:59:60Z"}},
            {"package":{"date":true}},
            {"package":{"date":false}},
            {"package":{"date":""}},
            {"package":{"date":"n/a"}},
            {"package":{"date":8640000000000000_i64}},
            {"package":{"date":8640000000000001_i64}},
            {"package":{"date":-8640000000000000_i64}},
            {"package":{"date":"+010000-01-01"}},
            {"package":{"date":"-000001-12-31"}},
            {"package":{"date":[2024.0]}},
            {"package":{"date":[["2024-02-29"]]}},
            {"package":{"date":[true]}},
            {"package":{"date":[]}},
            {"package":{"date":["Jan",1,"2024 GMT"]}},
            {"package":{"date":["Mon",["1 Jan","2024 01:02:03 UTC"]]}}
        ]});
        for detailed in [false, true] {
            let packages = results(records.clone(), detailed)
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
            assert_eq!(packages[6]["date"], "2024-03-02T00:00:00.000Z");
            assert_eq!(packages[7]["date"], "2023-12-31T23:32:00.000Z");
            assert_eq!(packages[8], json!({"date":null}));
            assert_eq!(packages[9]["date"], "1970-01-01T00:00:00.001Z");
            assert_eq!(packages[10]["date"], false);
            assert_eq!(packages[11]["date"], "");
            assert_eq!(packages[12], json!({"date":null}));
            assert_eq!(packages[13]["date"], "+275760-09-13T00:00:00.000Z");
            assert_eq!(packages[14], json!({"date":null}));
            assert_eq!(packages[15]["date"], "-271821-04-20T00:00:00.000Z");
            assert_eq!(packages[16]["date"], "+010000-01-01T00:00:00.000Z");
            assert_eq!(packages[17]["date"], "-000001-12-31T00:00:00.000Z");
            assert_eq!(packages[18]["date"], "2024-01-01T00:00:00.000Z");
            assert_eq!(packages[19]["date"], "2024-02-29T00:00:00.000Z");
            assert_eq!(packages[20], json!({"date":null}));
            assert_eq!(packages[21], json!({"date":null}));
            assert_eq!(packages[22]["date"], "2024-01-01T00:00:00.000Z");
            assert_eq!(packages[23]["date"], "2024-01-01T01:02:03.000Z");
        }
    }
}
