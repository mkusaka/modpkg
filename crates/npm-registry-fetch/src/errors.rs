//! npm-registry-fetch/lib/errors.js and check-response.js.
//! The CLI displays the error code only. Request URLs and response messages
//! can contain secrets, so details require explicit access by the caller.
use serde_json::Value;
use std::{fmt, io};
use ureq::http::{Response, StatusCode};
use url::Url;

pub struct HttpError {
    pub status: StatusCode,
    pub code: String,
    pub method: &'static str,
    pub package: Option<String>,
    pub body: Vec<u8>,
    /// Untrusted response headers. Excluded from Debug and Display.
    pub headers: ureq::http::HeaderMap,
    uri: String,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: registry request failed", self.code)
    }
}
impl fmt::Debug for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for HttpError {}

impl HttpError {
    pub fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
    /// Includes raw, untrusted server detail. Never print or log directly.
    pub fn message(&self) -> String {
        match self.code.as_str() {
            "EOTP" => return "OTP required for authentication".into(),
            "EAUTHIP" => return "Login is not allowed from your IP address".into(),
            _ => {}
        }
        let mut msg = format!("{} - {} {}", self.status, self.method, self.uri);
        if let Some(v) = self.json().filter(|v| v.is_object() || v.is_array()) {
            let detail = ["error", "message"]
                .iter()
                .find_map(|k| v[k].as_str().filter(|s| !s.is_empty()))
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string());
            if detail != "{}" {
                msg.push_str(" - ");
                msg.push_str(&detail);
            }
        }
        msg
    }
}

fn package(url: &Url) -> Option<String> {
    let path = url.path().strip_prefix('/')?;
    if path.starts_with('-') {
        return None;
    }
    let mut segments = path.split('/');
    let raw = if segments.any(|s| s == "_rewrite") {
        // decodeURIComponent(undefined) yields the string "undefined".
        segments.next().unwrap_or("undefined")
    } else {
        path.rsplit('/').next()?
    };
    // packageName uses decodeURIComponent, not form decoding. Reject
    // malformed escapes and UTF-8 instead of inventing a package id.
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((plain, escaped)) = rest.split_once('%') {
        let (pair, tail) = escaped.split_at_checked(2)?;
        if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        bytes.extend_from_slice(plain.as_bytes());
        bytes.push(u8::from_str_radix(pair, 16).ok()?);
        rest = tail;
    }
    bytes.extend_from_slice(rest.as_bytes());
    String::from_utf8(bytes).ok()
}

// npm/npm-registry-fetch v20.0.1 test/errors.js "pkgid _rewrite",
// "pkgid tie fighter" and lib/errors.js packageName decoding.
#[test]
fn package_ids_require_complete_escapes_and_valid_utf8() {
    for (path, expected) in [
        ("-/search", None),
        ("x/_rewrite/@scope%2fpkg/latest", Some("@scope/pkg")),
        ("x/_rewrite", Some("undefined")),
        ("x/_rewrite/", Some("")),
        ("a%2Bb+c%26d", Some("a+b+c&d")),
        ("%e6%97%a5", Some("日")),
        ("%EF%BF%BD", Some("\u{fffd}")),
        ("@abc%FF", None),
        ("demo%2", None),
        ("demo%+2", None),
    ] {
        let url = Url::parse(&format!("https://example.test/{path}")).unwrap();
        assert_eq!(package(&url).as_deref(), expected, "{path}");
    }
}

pub(super) fn response(
    method: &'static str,
    url: &Url,
    spec: Option<&str>,
    res: &mut Response<ureq::Body>,
) -> io::Error {
    let status = res.status();
    let challenge = res
        .headers()
        .get("www-authenticate")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let contains = |name: &str| {
        challenge
            .split(',')
            .any(|s| s.trim().eq_ignore_ascii_case(name))
    };
    let ip = contains("ipaddress");
    let otp = contains("otp");
    let missing = challenge.is_empty();
    let body = res
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .unwrap_or_default();
    let code = if status == 401 && ip {
        "EAUTHIP".into()
    } else if status == 401
        && (otp || missing && String::from_utf8_lossy(&body).contains("one-time pass"))
    {
        "EOTP".into()
    } else {
        format!("E{}", status.as_u16())
    };
    let mut uri = url.clone();
    uri.set_query(None);
    uri.set_fragment(None);
    io::Error::other(HttpError {
        status,
        method,
        code,
        package: spec
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| package(url)),
        body,
        headers: std::mem::take(res.headers_mut()),
        uri: uri.into(),
    })
}
