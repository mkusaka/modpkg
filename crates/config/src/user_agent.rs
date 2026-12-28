//! npm config's user-agent flattener. Keep runtime data outside the static
//! template and only update the supplied child process environment.
use crate::{Config, Env};
use serde_json::{Map, Value};

#[derive(Clone, Copy)]
pub struct Runtime<'a> {
    pub node_version: &'a str,
    pub npm_version: &'a str,
    pub platform: &'a str,
    pub arch: &'a str,
    pub ci_name: Option<&'a str>,
}

fn ci_token(runtime: Runtime<'_>, env: &Env) -> String {
    let Some(name) = runtime.ci_name.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let name = name.to_lowercase().replace(' ', "-");
    let mut token = format!("ci/{name}");
    if (name == "github-actions" || env.get("GITHUB_ACTIONS").is_some_and(|v| !v.is_empty()))
        && let Some(url) = env
            .get("GITHUB_SERVER_URL")
            .and_then(|url| url::Url::parse(url.trim()).ok())
        && let Some(host) = url.host_str()
    {
        let subtype = match host {
            "github.com" => match env.get("RUNNER_ENVIRONMENT").map(|s| s.trim()) {
                Some("github-hosted") => "dotcom-hosted",
                Some("self-hosted") => "dotcom-selfhosted",
                _ => "dotcom",
            },
            s if s == "ghe.com" || s.ends_with(".ghe.com") => "ghecom",
            _ => "ghes",
        };
        token.push('/');
        token.push_str(subtype);
    }
    token
}

impl Config {
    /// Flatten the transport header separately from the user's raw template.
    pub fn set_registry_runtime(&mut self, runtime: Runtime<'_>, env: &Env, workspace: bool) {
        self.registry_user_agent = None;
        if self.interpolated("user-agent")
            || self.source("user-agent") == Some(crate::Source::Project)
        {
            return;
        }
        let layers = self.display_layers();
        let template = layers
            .values()
            .rev()
            .find_map(|layer| layer.get("user-agent"))
            .and_then(Value::as_str);
        self.registry_user_agent = template.map(|s| render(s, workspace, runtime, env));
    }

    pub fn registry_user_agent(&self) -> Option<&str> {
        self.registry_user_agent.as_deref()
    }

    pub fn flat_with_runtime(
        &self,
        now_millis: i64,
        runtime: Runtime<'_>,
        child: &mut Env,
    ) -> Map<String, Value> {
        let mut flat = self.flat_at(now_millis);
        // Keep expanded environment secrets out of user-agent headers.
        if self.interpolated("user-agent") {
            flat.remove("userAgent");
            return flat;
        }
        let Some(template) = flat.get("userAgent").and_then(Value::as_str) else {
            return flat;
        };
        let workspaces = self.get("workspaces") == Some("true")
            || self.get_all("workspace").iter().any(|s| !s.is_empty());
        let result = render(template, workspaces, runtime, child);
        child.insert("npm_config_user_agent".into(), result.clone());
        flat.insert("userAgent".into(), result.into());
        flat
    }
}

pub(crate) fn render(
    template: &str,
    workspaces: bool,
    runtime: Runtime<'_>,
    child: &Env,
) -> String {
    let ci = ci_token(runtime, child);
    let mut result = String::new();
    let mut rest = template;
    while let Some((head, tail)) = rest.split_once('{') {
        result.push_str(head);
        let Some((name, after)) = tail.split_once('}') else {
            result.push('{');
            rest = tail;
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "node-version" => result.push_str(runtime.node_version),
            "npm-version" => result.push_str(runtime.npm_version),
            "platform" => result.push_str(runtime.platform),
            "arch" => result.push_str(runtime.arch),
            "ci" => result.push_str(&ci),
            "workspaces" => result.push_str(if workspaces { "true" } else { "false" }),
            _ => {
                result.push('{');
                result.push_str(name);
                result.push('}');
            }
        }
        rest = after;
    }
    result.push_str(rest);
    result.trim().to_owned()
}
