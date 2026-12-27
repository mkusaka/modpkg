//! Structured npm/cli lib/utils/error-message.js reports for library callers.
//! The command-line adapter uses its own branding and narrower diagnostic
//! output. A structured report must never be written wholesale to a debug log.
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
        let detail = || describe(&format!("{code}: {msg}")).1;
        match code {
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
                json!({
                    "summary":[["","This operation requires a one-time password."]],
                    "detail":[
                        ["","Open this URL in your browser to authenticate:"],
                        ["",format!("  {auth}")],
                        ["",""],
                        ["","After authenticating, your token can be retrieved from:"],
                        ["",format!("  {done}")]
                    ],
                    "json":{"authUrl":auth,"doneUrl":done}
                })
            }
            "ENOAUDIT" => pair("audit", msg, ""),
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
            "ENEEDAUTH" => {
                let advice = detail().replace("mod login", "npm login");
                pair("need auth", msg, &advice)
            }
            "ECONNRESET" | "ENOTFOUND" | "ETIMEDOUT" | "ERR_SOCKET_TIMEOUT" | "EAI_FAIL" => {
                let advice = detail().replace("mod help config", "npm help config");
                pair("network", msg, &advice)
            }
            "ETARGET" => pair("notarget", msg, &detail()),
            "E403" => pair("403", msg, &detail()),
            "EROFS" => pair("rofs", msg, &detail()),
            "ENOSPC" => pair("nospc", msg, &detail()),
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
