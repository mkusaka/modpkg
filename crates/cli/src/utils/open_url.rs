//! Port of npm/cli lib/utils/open-url.js. Only allow a local file for help.
use modpkg_config::{Config, Source};
use std::{fmt::Write, path::Path, process::Command};
use url::Url;

fn encode_uri(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b";,/?:@&=+$#-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

fn attempt(
    raw: &str,
    manual: bool,
    launch: impl FnOnce(&str) -> Result<bool, String>,
) -> Result<Option<String>, String> {
    let url = encode_uri(raw);
    if !Url::parse(&url)
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https") || (manual && u.scheme() == "file"))
    {
        return Err(format!("Invalid URL: {url}"));
    }
    Ok((!launch(&url)?).then_some(url))
}
// Never execute a browser configured by the checked-out project. Pass the
// validated URL as a single argument without interpreting a shell command.
pub fn open(cfg: &Config, url: &str, manual: bool) -> Result<Option<String>, String> {
    if cfg.get("no-browser") == Some("true")
        || !matches!(
            cfg.source("browser"),
            Some(Source::Cli | Source::Environment)
        )
    {
        return Ok(Some(encode_uri(url)));
    }
    let Some(browser) = cfg
        .get("browser")
        .filter(|v| !matches!(*v, "false" | "true" | ""))
    else {
        return Ok(Some(encode_uri(url)));
    };
    if !Path::new(browser).is_absolute() {
        return Err("EUSAGE: --browser requires an absolute executable path".into());
    }
    #[cfg(windows)]
    if !Path::new(browser)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("EUSAGE: --browser requires a Windows executable".into());
    }
    attempt(url, manual, |encoded| {
        match Command::new(browser).arg(encoded).status() {
            Ok(s) if s.success() => Ok(true),
            Ok(s) if s.code() == Some(127) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
            Ok(s) => Err(format!("Failed to open browser ({s})")),
        }
    })
}

pub fn message(title: &str, url: &str, json: bool) -> serde_json::Value {
    if json {
        serde_json::json!({"title":title,"url":url})
    } else {
        serde_json::Value::String(format!("{title}:\n{url}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOME: &str = "https://www.npmjs.com";

    #[test]
    fn opens_url() {
        let mut opened = None;
        let result = attempt(HOME, false, |url| {
            opened = Some(url.to_string());
            Ok(true)
        })
        .unwrap();
        assert_eq!(opened.as_deref(), Some(HOME));
        assert_eq!(result, None);
    }
    #[test]
    fn invalid_protocols() {
        for url in [
            "ftp://www.npmjs.com",
            "file:///usr/local/bin/ls",
            "git+ssh://user@host:repo.git",
            "http://",
        ] {
            let error = attempt(url, false, |_| panic!("invalid URL reached browser")).unwrap_err();
            assert_eq!(error, format!("Invalid URL: {url}"));
        }
    }
    #[test]
    fn explicit_manual() {
        let path = "file:///man/page/npm-install";
        assert_eq!(
            attempt(path, true, |url| {
                assert_eq!(url, path);
                Ok(true)
            }),
            Ok(None)
        );
    }
    #[test]
    fn encode_before_launch() {
        assert_eq!(
            attempt("https://www.npmjs.com/|cat", false, |url| {
                assert_eq!(url, "https://www.npmjs.com/%7Ccat");
                Ok(true)
            }),
            Ok(None)
        );
        assert_eq!(encode_uri("a b/%20?x=é#ok"), "a%20b/%2520?x=%C3%A9#ok");
    }
    #[test]
    fn disabled() {
        let cfg = Config::default();
        let url = open(&cfg, HOME, false).unwrap().unwrap();
        assert_eq!(
            message("npm home", &url, false),
            "npm home:\nhttps://www.npmjs.com"
        );
        assert_eq!(
            message("npm home", &url, true),
            serde_json::json!({"title":"npm home","url":"https://www.npmjs.com"})
        );
    }
    #[test]
    fn missing_command() {
        let mut opened = None;
        let url = attempt(HOME, false, |url| {
            opened = Some(url.to_owned());
            Ok(false)
        })
        .unwrap()
        .unwrap();
        assert_eq!(opened.as_deref(), Some(HOME));
        assert_eq!(
            message("npm home", &url, false),
            "npm home:\nhttps://www.npmjs.com"
        );
    }
    #[test]
    fn failed_opener() {
        assert_eq!(
            attempt(HOME, false, |_| Err("failed".into())),
            Err("failed".into())
        );
    }
}
