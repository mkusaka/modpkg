//! npm config's user-agent flattener. Keep runtime data outside the static
//! template and only update the supplied child process environment.
use crate::{Config, Env, typed_field::js_space};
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
            .and_then(|url| url::Url::parse(url.trim_matches(js_space)).ok())
        && let Some(host) = url.host_str()
    {
        let runner = env
            .get("RUNNER_ENVIRONMENT")
            .map(|s| s.trim_matches(js_space));
        // URL normalizes special schemes, but npm explicitly lowercases
        // hostname even for custom schemes with an opaque host.
        let subtype = match host.to_ascii_lowercase().as_str() {
            "github.com" => match runner {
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
        let filters = self.get_all("workspace");
        let workspaces = self.get("workspaces") == Some("true") || !filters.is_empty();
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
    let substitutions = [
        ("node-version}", runtime.node_version),
        ("npm-version}", runtime.npm_version),
        ("platform}", runtime.platform),
        ("arch}", runtime.arch),
        ("ci}", ci.as_str()),
        ("workspaces}", if workspaces { "true" } else { "false" }),
    ];
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((head, tail)) = rest.split_once('{') {
        result.push_str(head);
        let token = substitutions.iter().find(|(pattern, _)| {
            tail.get(..pattern.len())
                .is_some_and(|name| name.eq_ignore_ascii_case(pattern))
        });
        if let Some((pattern, value)) = token {
            result.push_str(value);
            rest = &tail[pattern.len()..];
        } else {
            // An unknown opening brace must not consume a later token.
            result.push('{');
            rest = tail;
        }
    }
    result.push_str(rest);
    let start = result.len() - result.trim_start_matches(js_space).len();
    if start > 0 {
        result.drain(..start);
    }
    result.truncate(result.trim_end_matches(js_space).len());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> Runtime<'static> {
        Runtime {
            node_version: "v24.0.0",
            npm_version: "11.0.0",
            platform: "linux",
            arch: "arm64",
            ci_name: None,
        }
    }

    // npm/cli 7acc3775 user-agent flatten trims URL, runner environment
    // and the final substituted template with String.prototype.trim.
    #[test]
    fn user_agent_trims_ecmascript_spaces_after_replacement() {
        let mut env = Env::new();
        let mut node = runtime();
        let raw = "\u{feff} {arch} {ci}\u{feff}";
        assert_eq!(render(raw, false, node, &env), "arm64");
        let raw = "\u{85} {arch} \u{85}";
        assert_eq!(render(raw, false, node, &env), "\u{85} arm64 \u{85}");

        node.ci_name = Some("GitHub Actions");
        let server = "\u{feff}https://github.com";
        env.insert("GITHUB_SERVER_URL".into(), server.into());
        env.insert("RUNNER_ENVIRONMENT".into(), "self-hosted\u{feff}".into());
        let expected = "ci/github-actions/dotcom-selfhosted";
        assert_eq!(render("{ci}", false, node, &env), expected);
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "user-agent github actions ci variants", extended to opaque hosts.
    #[test]
    fn ci_host_matching_lowercases_custom_scheme_hosts() {
        let mut env = Env::new();
        let mut node = runtime();
        node.ci_name = Some("GitHub Actions");
        for (url, expected) in [
            ("ssh://GitHub.COM", "ci/github-actions/dotcom"),
            ("ssh://Org.GHE.COM", "ci/github-actions/ghecom"),
            ("ssh://GHE.COM", "ci/github-actions/ghecom"),
            ("ssh://github.example.com", "ci/github-actions/ghes"),
        ] {
            env.insert("GITHUB_SERVER_URL".into(), url.into());
            assert_eq!(render("{ci}", false, node, &env), expected);
        }
    }

    // npm/cli 7acc3775 workspaces/config/test/definitions/definitions.js
    // "user-agent" uses the workspace list length, including an empty value.
    #[test]
    fn workspace_flag_counts_elements_without_filtering_their_text() {
        let mut config = Config::default();
        let mut child = Env::new();
        for (values, expected) in [
            (vec![], "scope/false"),
            (vec!["foo".to_owned()], "scope/true"),
            (vec![String::new()], "scope/true"),
        ] {
            let layer = config.layers.entry(crate::Source::Cli).or_default();
            layer.insert("user-agent".into(), vec!["scope/{workspaces}".into()]);
            layer.insert("workspace".into(), values);
            let flat = config.flat_with_runtime(0, runtime(), &mut child);
            assert_eq!(flat["userAgent"], expected);
            assert_eq!(child["npm_config_user_agent"], expected);
            assert_eq!(config.get("user-agent"), Some("scope/{workspaces}"));
        }
    }

    // npm/cli 7acc3775 workspaces/config/lib/definitions/definitions.js
    // replaces each user-agent token globally, including nested braces.
    #[test]
    fn literal_braces_do_not_hide_known_user_agent_tokens() {
        let env = Env::new();
        let template = "{{ArCh}} {custom:{Node-Version}} {unknown} {ARCH} {";
        let expected = "{arm64} {custom:v24.0.0} {unknown} arm64 {";
        assert_eq!(render(template, false, runtime(), &env), expected);
        let nested = "{前置{PLATFORM}/{workspaces}";
        assert_eq!(render(nested, true, runtime(), &env), "{前置linux/true");
    }
}
