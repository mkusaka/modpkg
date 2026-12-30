//! Search requests from libnpmsearch, text and JSON projections from format-search-stream.
use modpkg_config::Config;
use modpkg_libnpmsearch::Options;
use regex_automata::meta::Regex;
use serde_json::Value;
use std::io::IsTerminal;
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
        } else if c == '\x1b' && chars.next_if_eq(&']').is_some() {
            // OSC spans end with BEL or ST. Do not expose their arguments.
            while let Some(ch) = chars.next() {
                if ch == '\x07'
                    || ch == '\u{9c}'
                    || (ch == '\x1b' && chars.next_if_eq(&'\\').is_some())
                {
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
        // format-search-stream uses a non-global /[,\s]+/ replacement
        // followed by split(' '). Later commas and empty tokens survive.
        let delimiter =
            |c: char| c == ',' || c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}');
        let mut keywords = s.to_owned();
        if let Some(start) = s.find(delimiter) {
            let end = s.len() - s[start..].trim_start_matches(delimiter).len();
            keywords.replace_range(start..end, " ");
        }
        keywords.split(' ').map(plain).collect()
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
// format-search-stream filters the original metadata before formatting
// string keywords into individual display tokens.
fn exclusion_text(pkg: &Value) -> String {
    let maintainers = pkg["maintainers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["username"].as_str());
    let keywords = pkg["keywords"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    pkg["name"]
        .as_str()
        .into_iter()
        .chain(maintainers)
        .chain(keywords)
        .chain(pkg["keywords"].as_str())
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn paint(text: &str, color: u8, enabled: bool) -> String {
    if enabled && !text.is_empty() {
        format!("\x1b[{color}m{text}\x1b[39m")
    } else {
        text.to_owned()
    }
}

fn highlight(input: &str, terms: &[&str], blue: bool) -> String {
    let mut fragments = vec![(input, false)];
    for term in terms {
        let mut next = vec![];
        for (mut text, highlighted) in fragments {
            if highlighted {
                next.push((text, true));
                continue;
            }
            let mut start = 0;
            while start < text.len() {
                if let Some(part) = text.get(start..start + term.len())
                    && part.to_lowercase() == *term
                {
                    next.push((&text[..start], false));
                    next.push((part, true));
                    text = &text[start + part.len()..];
                    start = 0;
                } else {
                    start += text[start..].chars().next().unwrap().len_utf8();
                }
            }
            next.push((text, false));
        }
        fragments = next;
    }
    let mut out = String::new();
    if blue {
        out.push_str("\x1b[34m")
    }
    for (text, mark) in fragments {
        if mark {
            out.push_str(&paint(text, 36, true));
            if blue {
                out.push_str("\x1b[34m")
            }
        } else {
            out.push_str(text)
        }
    }
    if blue {
        out.push_str("\x1b[39m")
    }
    out
}

pub fn search(args: &[String], exit_json: &mut bool) -> Result<(), String> {
    // nopt treats every operand after the first separator as query text.
    let mut parts = args.splitn(2, |arg| arg == "--");
    let args = parts
        .next()
        .unwrap_or_default()
        .iter()
        .map(|s| match s.as_str() {
            "-p" => "--parseable".into(),
            "-l" => "--long".into(),
            _ => s.clone(),
        })
        .collect::<Vec<_>>();
    let options = super::workspaces::package_args(&args)?;
    let (cfg, mut terms) = super::config::parse_registry_read(&options, &args, "search")?;
    super::config::log_discovery(&cfg);
    crate::base_cmd::warn_force(&cfg);
    let json = cfg.get("json") == Some("true");
    *exit_json = json;
    // Search ignores the implicit workspace from prefix discovery. Explicit
    // selectors at a project root are rejected before fetching metadata.
    if cfg
        .get_all_at(modpkg_config::Source::Default, "workspace")
        .is_empty()
        && super::workspaces::requested(&args, &cfg)?
    {
        return Err("ENOWORKSPACES: This command does not support workspaces.".into());
    }
    super::run_script::engines::check_project_developer(&cfg)?;
    if let Some(literal) = parts.next() {
        terms.extend_from_slice(literal);
    }
    search_with(&cfg, &terms, json, modpkg_libnpmsearch::search)
}

fn search_with(
    cfg: &Config,
    terms: &[String],
    json: bool,
    fetch: impl FnOnce(&Config, &[String], &Options) -> Result<Vec<Value>, String>,
) -> Result<(), String> {
    let query = terms
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect::<Vec<_>>();
    if query.is_empty() {
        return Err("search must be called with arguments".into());
    }
    let limit = cfg.get("searchlimit").unwrap_or("20");
    let mut options = Options::parse(cfg.get("searchopts").unwrap_or(""))?;
    options.limit = limit.parse().map_err(|_| "EUSAGE: invalid searchlimit")?;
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
    let data = fetch(cfg, &query, &options)?;
    let mut packages = vec![];
    let parseable = cfg.get("parseable") == Some("true");
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
    let mut highlights = query.iter().map(String::as_str).collect::<Vec<_>>();
    highlights.sort_by_key(|s| s.len());
    for obj in &data {
        let p = if options.detailed {
            &obj["package"]
        } else {
            obj
        };
        let name = plain(p["name"].as_str().ok_or("missing search package name")?);
        if !exclude.is_empty() {
            let haystack = exclusion_text(p);
            if literals.iter().any(|s| haystack.contains(s))
                || expressions.iter().any(|re| re.is_match(&haystack))
            {
                continue;
            }
        }
        packages.push(obj);
        if json {
            continue;
        }
        let (maintainers, keywords) = words(p);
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
            let title = if color && highlights.contains(&name.as_str()) {
                paint(&name, 36, true)
            } else if color {
                highlight(&name, &highlights, true)
            } else {
                name.clone()
            };
            println!("{title}");
            if !description.is_empty() {
                println!(
                    "{}",
                    if color {
                        highlight(&description, &highlights, false)
                    } else {
                        description
                    }
                );
            }
            let publisher = plain(p["publisher"]["username"].as_str().unwrap_or(""));
            let publisher = if publisher.is_empty() {
                paint("???", 33, color)
            } else {
                paint(&publisher, 34, color)
            };
            println!(
                "Version {} published {} by {publisher}\nMaintainers: {maintainers}",
                paint(&version, 34, color),
                paint(&date, 34, color)
            );
            let joined = keywords
                .iter()
                .map(|k| paint(k, 36, color && highlights.contains(&k.as_str())))
                .collect::<Vec<_>>()
                .join(" ");
            if !joined.is_empty() {
                println!("Keywords: {joined}");
            }
            println!("{}\n", paint(&format!("https://npm.im/{name}"), 34, color));
        }
    }
    if json {
        // npm emits each JSON stream chunk through its line-oriented output API.
        if packages.is_empty() {
            println!("\n[]\n");
        } else {
            println!("[\n");
            for (i, package) in packages.iter().enumerate() {
                if i != 0 {
                    println!("\n,\n");
                }
                let text = modpkg_package_json::render_js_json(package, "").unwrap();
                println!("{text}");
            }
            println!("]\n");
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn api_response_error() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().display().to_string();
        let env = BTreeMap::from([("HOME".into(), home.clone()), ("PREFIX".into(), home)]);
        let cfg = Config::load_from(temp.path(), &env, &BTreeMap::new(), None).unwrap();
        let error = search_with(&cfg, &["foo".into()], false, |_, query, _| {
            assert_eq!(query, ["foo"]);
            Err("ERR".into())
        })
        .unwrap_err();
        assert_eq!(error, "ERR");
    }
}
