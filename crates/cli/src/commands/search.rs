//! Search requests from libnpmsearch, text and JSON projections from format-search-stream.
use regex_automata::meta::Regex;
use serde_json::Value;
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.next_if_eq(&'[').is_some() {
            for code in chars.by_ref() {
                if ('@'..='~').contains(&code) {
                    break;
                }
            }
        } else if c == '\t' {
            out.push(' ');
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}
fn words(pkg: &Value) -> (String, Vec<String>) {
    let maintainers = pkg["maintainers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["username"].as_str().map(plain))
        .collect::<Vec<_>>()
        .join(" ");
    let keywords = if let Some(s) = pkg["keywords"].as_str() {
        s.split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(plain)
            .collect()
    } else {
        pkg["keywords"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(plain))
            .collect()
    };
    (maintainers, keywords)
}
pub fn search(args: &[String], json: bool) -> Result<(), String> {
    let args = args
        .iter()
        .map(|s| match s.as_str() {
            "-p" => "--parseable".into(),
            "-l" => "--long".into(),
            _ => s.clone(),
        })
        .collect::<Vec<_>>();
    let (cfg, terms) = super::config::parse_options(&args)?;
    let text = terms
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return Err("search must be called with arguments".into());
    }
    let limit = cfg.get("searchlimit").unwrap_or("20");
    let _: usize = limit.parse().map_err(|_| "EUSAGE: invalid searchlimit")?;
    let exclude = cfg.get("searchexclude").unwrap_or("").to_lowercase();
    let mut literals = vec![];
    let mut expressions = vec![];
    for pattern in exclude.split_whitespace() {
        if let Some(raw) = pattern.strip_prefix('/') {
            let pattern = raw.strip_suffix('/').unwrap_or(raw);
            let re = Regex::new(pattern).map_err(|_| "EUSAGE: invalid searchexclude expression")?;
            expressions.push(re);
        } else {
            literals.push(pattern);
        }
    }
    let mut url = super::ping::endpoint(
        cfg.get("registry").ok_or("Invalid registry")?,
        "-/v1/search",
    )?;
    url.query_pairs_mut().extend_pairs([
        ("text", text.as_str()),
        ("size", limit),
        ("from", "0"),
        ("quality", "0.65"),
        ("popularity", "0.98"),
        ("maintenance", "0.5"),
    ]);
    let bytes = modpkg_npm_registry_fetch::get_with_config(url.as_str(), &cfg)
        .map_err(|e| e.to_string())?;
    let data: Value =
        serde_json::from_slice(&bytes).map_err(|_| "EJSONPARSE: invalid search response")?;
    let mut packages = vec![];
    let parseable = cfg.get("parseable") == Some("true");
    for obj in data["objects"].as_array().ok_or("invalid search results")? {
        let p = &obj["package"];
        let name = plain(p["name"].as_str().ok_or("missing search package name")?);
        let (maintainers, keywords) = words(p);
        let haystack = format!("{name} {maintainers} {}", keywords.join(" ")).to_lowercase();
        if literals.iter().any(|s| haystack.contains(s))
            || expressions.iter().any(|re| re.is_match(&haystack))
        {
            continue;
        }
        packages.push(p);
        if json {
            continue;
        }
        let description = plain(p["description"].as_str().unwrap_or(""));
        let version = plain(p["version"].as_str().unwrap_or(""));
        let date = plain(
            p["date"]
                .as_str()
                .and_then(|s| s.get(..10))
                .unwrap_or("prehistoric"),
        );
        if parseable {
            let mut columns = vec![name];
            if !description.is_empty() {
                columns.push(description);
            }
            columns.extend([date, version, keywords.join(",")]);
            println!("{}", columns.join("\t"));
        } else {
            println!("{name}");
            if !description.is_empty() {
                println!("{description}");
            }
            let publisher = plain(p["publisher"]["username"].as_str().unwrap_or("???"));
            println!(
                "Version {version} published {date} by {publisher}\nMaintainers: {maintainers}"
            );
            if !keywords.is_empty() {
                println!("Keywords: {}", keywords.join(" "));
            }
            println!("https://npm.im/{name}\n");
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&packages).unwrap());
    } else if packages.is_empty() && !parseable {
        println!(
            "No matches found for {}",
            terms
                .iter()
                .map(|s| serde_json::to_string(s).unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    Ok(())
}
