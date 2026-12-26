//! Rust port of npm/cli workspaces/libnpmsearch/lib/index.js.
use chrono::{DateTime, SecondsFormat};
use modpkg_config::Config;
use modpkg_npm_registry_fetch::{endpoint, get_with_config};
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
fn results(bytes: &[u8], detailed: bool) -> Result<Vec<Value>, String> {
    let mut response: Value =
        serde_json::from_slice(bytes).map_err(|_| "EJSONPARSE: invalid search response")?;
    let Value::Array(mut objects) = response
        .get_mut("objects")
        .ok_or("invalid search results")?
        .take()
    else {
        return Err("invalid search results".into());
    };
    for obj in &mut objects {
        let pkg = obj
            .get_mut("package")
            .filter(|p| p.is_object())
            .ok_or("missing search package")?;
        if let Some(date) = pkg["date"].as_str()
            && let Ok(parsed) = DateTime::parse_from_rfc3339(date)
        {
            pkg["date"] = parsed
                .to_utc()
                .to_rfc3339_opts(SecondsFormat::Millis, true)
                .into();
        }
        if !detailed {
            *obj = pkg.take();
        }
    }
    Ok(objects)
}
pub fn search(cfg: &Config, terms: &[String], options: &Options) -> Result<Vec<Value>, String> {
    let url = search_url(
        cfg.get("registry").ok_or("Invalid registry")?,
        terms,
        options,
    )?;
    let bytes = get_with_config(url.as_str(), cfg).map_err(|e| e.to_string())?;
    results(&bytes, options.detailed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn all_results_and_detailed_format() {
        let data=json!({"objects":[
            {"package":{"name":"cool","version":"1.0.0","date":"2024-01-01T01:00:00+03:00"},"score":{"final":0.8}},
            {"package":{"name":"foo","version":"2.0.0"}}
        ]}).to_string();
        let packages = results(data.as_bytes(), false).unwrap();
        assert_eq!(packages[0]["date"], "2023-12-31T22:00:00.000Z");
        assert_eq!(packages[1]["name"], "foo");
        let detail = results(data.as_bytes(), true).unwrap();
        assert_eq!(detail[0]["score"]["final"], 0.8);
        assert_eq!(detail[0]["package"], packages[0]);
    }
}
