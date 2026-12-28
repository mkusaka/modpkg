//! Structured npm/cli lib/utils/error-message.js reports for library callers.
//! The command-line adapter uses its own branding and narrower diagnostic
//! output. A structured report must never be written wholesale to a debug log.
#[path = "error_report/explain_eresolve.rs"]
pub mod explain_eresolve;
use crate::error_message::{describe, redact};
use serde_json::{Value, json};

pub struct Context<'a> {
    pub command: Option<&'a str>,
    pub node: &'a str,
    pub npm: &'a str,
    pub color: bool,
}

fn text(value: &Value) -> String {
    redact(value.as_str().unwrap_or_default()).into_owned()
}

fn pair(title: &str, message: &str, detail: &str) -> Value {
    let mut result = json!({"summary":[[title,message]],"detail":[]});
    if !detail.is_empty() {
        result["detail"] = json!([[title, detail]]);
    }
    result
}

/// These errors need no extra fields from npm's Error object. Keep the
/// terminal label separate from the unlabelled JSON summary and detail.
pub struct LabeledReport<'a> {
    pub code: &'a str,
    pub label: &'static str,
    pub summary: &'a str,
    pub detail: String,
}

pub fn labeled_report(message: &str) -> Option<LabeledReport<'_>> {
    let (code, _) = message.split_once(": ")?;
    let label = match code {
        "ENEEDAUTH" => "need auth",
        "ENOAUDIT" => "audit",
        "ECONNRESET" | "ENOTFOUND" | "ETIMEDOUT" | "ERR_SOCKET_TIMEOUT" | "EAI_FAIL" => "network",
        "ETARGET" => "notarget",
        "EROFS" => "rofs",
        "ENOSPC" => "nospc",
        _ => return None,
    };
    let (summary, detail) = describe(message);
    Some(LabeledReport {
        code,
        label,
        summary,
        detail,
    })
}

fn command_error(error: &Value, message: &str) -> Value {
    let mut detail = Vec::new();
    for (key, value) in [
        ("cause", &error["cause"]["message"]),
        ("signal", &error["signal"]),
    ] {
        if value.as_str().is_some_and(|s| !s.is_empty()) {
            detail.push(json!([key, text(value)]));
        }
    }
    if let Some(args) = error["args"].as_array()
        && error["cmd"].as_str().is_some_and(|s| !s.is_empty())
    {
        let mut row = vec![String::from("command"), text(&error["cmd"])];
        row.extend(args.iter().map(text));
        detail.push(json!(row));
    }
    for key in ["stdout", "stderr"] {
        if error[key].as_str().is_some_and(|s| !s.is_empty()) {
            detail.push(json!(["", text(&error[key]).trim()]));
        }
    }
    json!({"summary":[["",message]],"detail":detail})
}

/// Host context for permission errors. A missing cache means configuration
/// has not loaded. A host may opt in to a known public stack label supplied
/// separately from the untrusted error, never a raw backtrace.
pub struct Permissions<'a> {
    pub windows: bool,
    pub cache: Option<&'a str>,
    pub uid: u32,
    pub gid: u32,
    pub public_stack: Option<&'static str>,
}

impl Permissions<'_> {
    pub fn report(&self, error: &Value, mut verbose: impl FnMut(&str)) -> Value {
        let cache = self.cache.filter(|cache| {
            !self.windows
                && cache.starts_with('/')
                && cache.trim_matches('/').len() > 1
                && !cache.split('/').any(|s| matches!(s, "." | ".."))
                && cache
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._/ ".contains(&b))
                && ["path", "dest"].iter().any(|field| {
                    error[*field]
                        .as_str()
                        .is_some_and(|p| std::path::Path::new(p).starts_with(*cache))
                })
        });
        if let Some(cache) = cache {
            if let Some(label) = self.public_stack
                && error["stack"] == label
            {
                verbose(label);
            }
            let message = format!(
                "\nYour cache folder contains root-owned files, due to a bug in previous versions of npm which has since been addressed.\n\nTo permanently fix this problem, please run:\n  sudo chown -R {}:{} \"{cache}\"",
                self.uid, self.gid
            );
            return pair("", &message, "");
        }
        let reason = if self.windows {
            "It's possible that the file was already in use (by a text editor or antivirus), or that you lack permissions to access it."
        } else {
            "It is likely you do not have the permissions to access this file as the current user"
        };
        let message = format!(
            "\nThe operation was rejected by your operating system.\n{reason}\n\nIf you believe this might be a permissions issue, please double-check the permissions of the file and its containing directories, or try running the command again as root/Administrator."
        );
        let mut summary = json!({});
        for field in ["message", "code", "dest", "path"] {
            if error[field].is_string() {
                summary[field] = text(&error[field]).into();
            }
        }
        json!({"summary":[["",summary]],"detail":[["",message]]})
    }
}

pub(crate) const WEBAUTH_SUMMARY: &str = "This operation requires a one-time password.";

pub(crate) fn webauth_detail(auth: &str, done: &str) -> String {
    format!(
        "Open this URL in your browser to authenticate:\n  {auth}\n\nAfter authenticating, your token can be retrieved from:\n  {done}"
    )
}

fn challenge(error: &Value, message: &str) -> Value {
    let schemes = error["headers"]["www-authenticate"][0]
        .as_str()
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .collect::<Vec<_>>();
    let login = "To correct this please try logging in again with:\n  npm login";
    if schemes.contains(&"Bearer") {
        pair(
            "",
            "Unable to authenticate, your authentication token seems to be invalid.",
            login,
        )
    } else if schemes.contains(&"Basic") {
        let detail = [
            "If you were trying to login, change your password, create an authentication token or enable two-factor authentication then that means you likely typed your password in incorrectly.",
            "Please try again, or recover your password at:",
            "  https://www.npmjs.com/forgot",
            "",
            "If you were doing some other operation then your saved credentials are probably out of date.",
            login,
        ]
        .join("\n");
        pair("", "Incorrect or missing password.", &detail)
    } else {
        pair("", message, "")
    }
}

impl Context<'_> {
    /// The resolver receives the original diagnostic and separate color
    /// preferences for terminal and file output. No files are written here.
    pub fn report(
        &self,
        error: &Value,
        explain: impl FnOnce(&Value, bool, bool) -> (String, String),
    ) -> Value {
        let code = error["code"].as_str().unwrap_or_default();
        let message = if error.is_string() {
            text(error)
        } else {
            text(&error["message"])
        };
        let msg = message.as_str();
        let diagnostic = format!("{code}: {msg}");
        if let Some(report) = labeled_report(&diagnostic) {
            let advice = report
                .detail
                .replace("mod login", "npm login")
                .replace("mod help config", "npm help config");
            return pair(report.label, report.summary, &advice);
        }
        let detail = || describe(&diagnostic).1;
        match code {
            "EACCES" | "EPERM" => Permissions {
                windows: cfg!(windows),
                cache: None,
                uid: 0,
                gid: 0,
                public_stack: None,
            }
            .report(error, |_| {}),
            "ERESOLVE" => {
                let (explanation, file) = explain(error, self.color, false);
                json!({
                    "summary":[[code,msg]],"detail":[["",""],["",redact(&explanation)]],
                    "files":[["eresolve-report.txt",redact(&file)]]
                })
            }
            "EBADENGINE" => {
                let id = text(&error["pkgid"]);
                let reason = format!("Not compatible with your version of node/npm: {id}");
                let required = error
                    .get("required")
                    .map_or_else(|| "undefined".into(), ToString::to_string);
                let actual = json!({"node":self.node, "npm":self.npm});
                let info = format!("{reason}\nRequired: {required}\nActual:   {actual}");
                json!({"summary":[["engine",msg],["engine",reason]],"detail":[["notsup",info]]})
            }
            "EOTP" | "E401" if code == "EOTP" || msg.contains("one-time pass") => {
                let auth = text(&error["body"]["authUrl"]);
                let done = text(&error["body"]["doneUrl"]);
                if auth.is_empty() || done.is_empty() {
                    let (summary, advice) = describe("EOTP: ");
                    return pair("", summary, &advice);
                }
                let detail: Vec<_> = webauth_detail(&auth, &done)
                    .lines()
                    .map(|line| json!(["", line]))
                    .collect();
                json!({
                    "summary":[["",WEBAUTH_SUMMARY]],
                    "detail":detail,
                    "json":{"authUrl":auth,"doneUrl":done}
                })
            }
            "E401" => challenge(error, msg),
            "ENOLOCK" => {
                let title = self.command.unwrap_or_default();
                json!({
                    "summary":[[title,"This command requires an existing lockfile."]],
                    "detail":[
                        [title,"Try creating one first with: npm i --package-lock-only"],
                        [title,format!("Original error: {msg}")]
                    ]
                })
            }
            "ECONNREFUSED" => {
                let mut source = json!({"message":msg,"code":code});
                for key in ["file", "path", "pkgid"] {
                    if error[key].is_string() {
                        source[key] = text(&error[key]).into();
                    }
                }
                let advice = detail().replace("mod help config", "npm help config");
                json!({"summary":[["",source]],"detail":[["",advice]]})
            }
            "ENOGIT" => pair("", msg, &detail()),
            "EPUBLISHCONFLICT" => {
                let title = "publish fail";
                let (summary, detail) = describe("EPUBLISHCONFLICT: ");
                let rows: Vec<_> = detail
                    .replace("mod help version", "npm help version")
                    .lines()
                    .map(|line| json!([title, line]))
                    .collect();
                json!({"summary":[[title,summary]],"detail":rows})
            }
            "EISGIT" => {
                let path = text(&error["path"]);
                json!({
                    "summary":[["git",msg],["git",format!("  {path}")]],
                    "detail":[["git","Refusing to remove it. Update manually, or move it out of the way first."]]
                })
            }
            "EEXIST" => {
                let path = text(error.get("dest").unwrap_or(&error["path"]));
                json!({
                    "summary":[["",msg],["",format!("File exists: {path}")]],
                    "detail":[
                        ["","Remove the existing file and try again, or run npm"],
                        ["","with --force to overwrite files recklessly."]
                    ]
                })
            }
            "E403" => pair("403", msg, &detail()),
            "ENOENT" => {
                let initial = "This is related to npm not being able to find a file.\n";
                let mut advice = initial.to_owned();
                let file = text(&error["file"]);
                if !file.is_empty() {
                    advice.push_str(&format!("\nCheck if the file '{file}' is present."));
                }
                pair("enoent", msg, &advice)
            }
            "EMISSINGARG" | "EUNKNOWNTYPE" | "EINVALIDTYPE" | "ETOOMANYARGS" => pair(
                "typeerror",
                &text(&error["stack"]),
                "This is an error with npm itself. Please report this error at:\nhttps://github.com/npm/cli/issues",
            ),
            _ => command_error(error, msg),
        }
    }
}
