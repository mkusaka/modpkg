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

/// A command owns the terminal and the cancellation signal. A question
/// returns false on abort, or Interrupted when the user presses Ctrl-C.
pub struct Prompt<'a> {
    pub title: &'a str,
    pub question: &'a str,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub json: bool,
    pub output: &'a mut dyn FnMut(serde_json::Value),
    pub ask: &'a mut dyn FnMut(&str) -> std::io::Result<bool>,
}

pub fn open_with(
    cfg: &Config,
    url: &str,
    manual: bool,
    mut prompt: Option<Prompt<'_>>,
    launch: impl FnOnce(&str, Option<&str>) -> Result<i32, String>,
) -> Result<Option<String>, String> {
    let browser = cfg.get("browser");
    let disabled = cfg.get("no-browser") == Some("true") || browser == Some("false");
    if let Some(p) = &mut prompt {
        if !Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return Err(format!("Invalid URL: {url}"));
        }
        (p.output)(message(p.title, url, p.json));
        if disabled || !p.stdin_tty || !p.stdout_tty {
            return Ok(None);
        }
        match (p.ask)(p.question) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Err("canceled".into()),
            Err(e) => return Err(e.to_string()),
        }
    } else if disabled {
        return Ok(Some(encode_uri(url)));
    }

    // Never execute a browser configured by the checked-out project.
    let command = browser.filter(|v| {
        !matches!(*v, "true" | "")
            && matches!(
                cfg.source("browser"),
                Some(Source::Cli | Source::Environment)
            )
    });
    if command.is_none() && prompt.is_none() {
        return Ok(Some(encode_uri(url)));
    }
    // npm treats names such as "chrome" as a request for the default
    // opener. Never resolve them on PATH or pass them to a shell.
    let command = command.filter(|value| Path::new(value).is_absolute());
    let send = |encoded: &str| match launch(encoded, command)? {
        0 => Ok(true),
        127 => Ok(false),
        code => Err(format!("Failed to open browser ({code})")),
    };
    let fallback = attempt(url, manual, send)?;
    if let (Some(p), Some(encoded)) = (prompt, &fallback) {
        (p.output)(message(
            "Browser unavailable. Please open the URL manually",
            encoded,
            p.json,
        ));
        return Ok(None);
    }
    Ok(fallback)
}

pub fn open(cfg: &Config, url: &str, manual: bool) -> Result<Option<String>, String> {
    open_with(cfg, url, manual, None, launch_browser)
}

// Pass the validated URL as a single argument without a shell. Without a
// trusted, explicitly configured executable, display the manual URL.
fn launch_browser(encoded: &str, command: Option<&str>) -> Result<i32, String> {
    let Some(browser) = command else {
        return Ok(127);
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
    match Command::new(browser).arg(encoded).status() {
        Ok(s) if s.success() => Ok(0),
        Ok(s) if s.code() == Some(127) => Ok(127),
        Ok(s) => Err(format!("Failed to open browser ({s})")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(127),
        Err(e) => Err(e.to_string()),
    }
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
        let cfg = config("false");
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

    fn config(browser: &str) -> Config {
        use std::collections::BTreeMap;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().display().to_string();
        let env = BTreeMap::from([("HOME".into(), home.clone()), ("PREFIX".into(), home)]);
        let cli = BTreeMap::from([("browser".into(), browser.into())]);
        let cfg = Config::load_from(tmp.path(), &env, &cli, None).unwrap();
        assert_eq!(cfg.get("browser"), Some(browser));
        cfg
    }

    fn prompt(
        browser: &str,
        url: &str,
        tty: (bool, bool),
        json: bool,
        mut ask: impl FnMut(&str) -> std::io::Result<bool>,
        launch: impl FnOnce(&str, Option<&str>) -> Result<i32, String>,
    ) -> (Vec<serde_json::Value>, Result<Option<String>, String>) {
        let mut output = Vec::new();
        let result = open_with(
            &config(browser),
            url,
            false,
            Some(Prompt {
                title: "npm home",
                question: "prompt",
                stdin_tty: tty.0,
                stdout_tty: tty.1,
                json,
                output: &mut |value| output.push(value),
                ask: &mut ask,
            }),
            launch,
        );
        (output, result)
    }

    fn accept(question: &str) -> std::io::Result<bool> {
        assert_eq!(question, "prompt");
        Ok(true)
    }

    fn never(_: &str, _: Option<&str>) -> Result<i32, String> {
        panic!("unexpected browser launch")
    }

    #[test]
    fn non_interactive_prompt() {
        for (browser, tty) in [
            ("true", (false, false)),
            ("true", (false, true)),
            ("true", (true, false)),
            ("false", (true, true)),
        ] {
            let (out, result) = prompt(browser, HOME, tty, false, |_| panic!(), never);
            assert_eq!(result, Ok(None));
            assert_eq!(out, ["npm home:\nhttps://www.npmjs.com"]);
        }
    }

    #[test]
    fn confirm_before_opening() {
        let mut opened = false;
        let (out, result) = prompt("true", HOME, (true, true), false, accept, |url, cmd| {
            assert_eq!(url, HOME);
            assert_eq!(cmd, None);
            opened = true;
            Ok(0)
        });
        assert!(opened);
        assert_eq!(result, Ok(None));
        assert_eq!(out, ["npm home:\nhttps://www.npmjs.com"]);
    }

    #[test]
    fn prompt_browser_name() {
        let mut opened = false;
        let (out, result) = prompt("firefox", HOME, (true, true), false, accept, |url, cmd| {
            assert_eq!(url, HOME);
            assert_eq!(cmd, None);
            opened = true;
            Ok(0)
        });
        assert!(opened);
        assert_eq!(result, Ok(None));
        assert_eq!(out, ["npm home:\nhttps://www.npmjs.com"]);
    }

    #[test]
    fn configured_browser_name() {
        let cfg = config("chrome");
        let mut opened = false;
        let result = open_with(&cfg, HOME, false, None, |url, cmd| {
            assert_eq!(url, HOME);
            assert_eq!(cmd, None);
            opened = true;
            Ok(0)
        });
        assert!(opened);
        assert_eq!(result, Ok(None));
        // With no trusted executable, the real adapter returns a manual URL.
        assert_eq!(open(&cfg, HOME, false), Ok(Some(HOME.into())));
    }

    #[test]
    fn prompt_json() {
        let (out, result) = prompt("true", HOME, (true, true), true, accept, |_, _| Ok(0));
        assert_eq!(result, Ok(None));
        assert_eq!(out, [serde_json::json!({"title":"npm home","url":HOME})]);
    }

    #[test]
    fn invalid_prompt_url() {
        let url = "ftp://www.npmjs.com";
        let (out, result) = prompt("true", url, (true, true), false, |_| panic!(), never);
        assert_eq!(result, Err(format!("Invalid URL: {url}")));
        assert!(out.is_empty());
    }

    #[test]
    fn prompt_aborted() {
        let (_, result) = prompt("true", HOME, (true, true), false, |_| Ok(false), never);
        assert_eq!(result, Ok(None));
    }

    #[test]
    fn prompt_interrupted() {
        let interrupted = |_: &str| Err(std::io::ErrorKind::Interrupted.into());
        let (_, result) = prompt("true", HOME, (true, true), false, interrupted, never);
        assert_eq!(result, Err("canceled".into()));
    }

    #[test]
    fn prompt_opener_error() {
        let (_, result) = prompt("true", HOME, (true, true), false, accept, |url, _| {
            assert_eq!(url, HOME);
            Err("Opener failed".into())
        });
        assert_eq!(result, Err("Opener failed".into()));
    }

    #[test]
    fn prompt_command_missing() {
        let (out, result) = prompt("true", HOME, (true, true), false, accept, |url, _| {
            assert_eq!(url, HOME);
            Ok(127)
        });
        assert_eq!(result, Ok(None));
        assert_eq!(
            out,
            [
                "npm home:\nhttps://www.npmjs.com",
                "Browser unavailable. Please open the URL manually:\nhttps://www.npmjs.com",
            ]
        );
    }
}
