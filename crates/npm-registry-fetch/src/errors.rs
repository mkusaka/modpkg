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
        segments.next()?
    } else {
        path.rsplit('/').next()?
    };
    // Package scopes are URL-escaped. Do not reinterpret a literal plus as space.
    let query = format!("name={}", raw.replace('+', "%2B").replace('&', "%26"));
    Some(
        url::form_urlencoded::parse(query.as_bytes())
            .next()?
            .1
            .into_owned(),
    )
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
        package: spec.map(str::to_owned).or_else(|| package(url)),
        body,
        headers: std::mem::take(res.headers_mut()),
        uri: uri.into(),
    })
}
