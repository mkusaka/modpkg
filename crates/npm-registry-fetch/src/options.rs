//! Opt-in GET behavior. Never write registry-supplied text to the terminal.
use crate::{Config, request_with};
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use ureq::http::HeaderMap;
use url::Url;

type Logger<'a> = &'a dyn Fn(&str, &str, &str);

#[derive(Default)]
pub struct GetOptions<'a> {
    pub ignore_body: bool,
    /// Ask for npm's abbreviated install metadata. Other requests retain
    /// their normal Accept header, including full packument retries.
    pub install_metadata: bool,
    /// Cooperative cancellation between attempts and redirect hops. In-flight
    /// blocking socket operations remain subject to the configured timeout.
    pub signal: Option<&'a AtomicBool>,
    /// Level, heading and message. Notices are untrusted server text.
    pub log: Option<Logger<'a>>,
}

pub fn get_with_options(
    raw: &str,
    c: &Config,
    options: &GetOptions<'_>,
) -> io::Result<Option<Vec<u8>>> {
    request_with(raw, c, false, None, options, |body| {
        let body = body.with_config().limit(256 * 1024 * 1024);
        if options.ignore_body {
            io::copy(&mut body.reader(), &mut io::sink())?;
            Ok(Some(None))
        } else {
            match body.read_to_vec() {
                Ok(data) => Ok(Some(Some(data))),
                Err(ureq::Error::Io(_) | ureq::Error::Timeout(_)) => Ok(None),
                Err(_) => Err(io::Error::other("failed to read registry response")),
            }
        }
    })
    .map(|p| p.0)
}

impl GetOptions<'_> {
    pub(super) fn check(&self) -> io::Result<()> {
        if self.signal.is_some_and(|s| s.load(Ordering::Acquire)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "AbortError"));
        }
        Ok(())
    }

    pub(super) fn observe(&self, url: &Url, status: u16, headers: &HeaderMap, start: Instant) {
        let Some(log) = self.log else { return };
        let header = |key: &str| headers.get(key).and_then(|v| v.to_str().ok());
        if let Some(notice) =
            header("npm-notice").filter(|s| s.len() <= 1024 && !s.chars().any(char::is_control))
        {
            log("notice", "", &redact(notice));
        }
        let mut clean = url.clone();
        clean.set_query(None);
        clean.set_fragment(None);
        if clean.password().is_some() {
            let _ = clean.set_password(Some("***"));
        }
        let url = redact(clean.as_str());
        let ms = start.elapsed().as_millis();
        if let Some(cache) = header("x-local-cache-status").filter(|v| {
            matches!(
                *v,
                "hit" | "miss" | "revalidated" | "stale" | "updated" | "skip"
            )
        }) {
            log("http", "cache", &format!("{url} {ms}ms (cache {cache})"));
        } else {
            let mut msg = format!("GET {status} {url} {ms}ms");
            if let Some(n) = header("x-fetch-attempts")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| *n > 1)
            {
                msg.push_str(&format!(" attempt #{n}"));
            }
            log("http", "fetch", &msg);
        }
    }
}

// Elide the entire token even if its length changes.
fn redact(mut text: &str) -> String {
    let mut clean = String::new();
    while let Some((head, tail)) = text.split_once("npm_") {
        clean.push_str(head);
        clean.push_str("npm_***");
        text =
            tail.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    }
    clean.push_str(text);
    clean
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    #[test]
    fn redacted_log() {
        let logs = RefCell::new(Vec::new());
        let record = |level: &str, title: &str, msg: &str| {
            logs.borrow_mut().push(format!("{level} {title} {msg}"))
        };
        let opts = GetOptions {
            log: Some(&record),
            ..Default::default()
        };
        let url =
            Url::parse("http://username:password@example.com/foo/bar/baz?query=hidden#hidden")
                .unwrap();
        let mut headers = HeaderMap::new();
        opts.observe(&url, 200, &headers, Instant::now());
        headers.insert("x-local-cache-status", "hit".parse().unwrap());
        opts.observe(&url, 200, &headers, Instant::now());
        let token = Url::parse(&format!(
            "http://example.com/foo/bar/baz/npm_{}",
            "a".repeat(36)
        ))
        .unwrap();
        opts.observe(&token, 200, &HeaderMap::new(), Instant::now());
        let logs = logs.borrow();
        assert!(
            logs[0].starts_with("http fetch GET 200 http://username:***@example.com/foo/bar/baz ")
        );
        assert!(logs[1].starts_with("http cache http://username:***@example.com/foo/bar/baz "));
        assert!(logs[1].ends_with("ms (cache hit)"));
        assert!(logs[2].starts_with("http fetch GET 200 http://example.com/foo/bar/baz/npm_*** "));
        assert!(
            logs.iter()
                .all(|s| !s.contains("password") && !s.contains("hidden") && !s.contains("aaaa"))
        );
    }
}
