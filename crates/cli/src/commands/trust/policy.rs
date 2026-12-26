//! Provider-specific claims from npm/cli lib/commands/trust.
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Flags {
    pub yes: bool,
    publish: bool,
    staged: bool,
    values: BTreeMap<String, String>,
    contexts: Vec<String>,
}

impl Flags {
    pub fn parse(args: &[String]) -> Result<(Self, Vec<String>), String> {
        let mut flags = Self::default();
        let mut rest = vec![];
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            let (key, value) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
            match key {
                "--yes" | "-y" if value.is_none() => flags.yes = true,
                "--allow-publish" if value.is_none() => flags.publish = true,
                "--allow-stage-publish" | "--allow-staged-publish" if value.is_none() => {
                    flags.staged = true
                }
                "--file"
                | "--repo"
                | "--repository"
                | "--project"
                | "--environment"
                | "--env"
                | "--org-id"
                | "--project-id"
                | "--pipeline-definition-id"
                | "--vcs-origin"
                | "--context-id"
                | "--id" => {
                    let value = value
                        .or_else(|| iter.next().map(String::as_str))
                        .filter(|s| {
                            !s.trim().is_empty()
                                && !s.starts_with('-')
                                && !s.chars().any(char::is_control)
                        })
                        .ok_or("EUSAGE: missing trust option value")?;
                    let key = match key {
                        "--repo" => "repository",
                        "--env" => "environment",
                        other => &other[2..],
                    };
                    if key == "context-id" {
                        flags.contexts.push(value.into())
                    } else if flags.values.insert(key.into(), value.into()).is_some() {
                        return Err("EUSAGE: duplicate trust option".into());
                    }
                }
                _ => rest.push(arg.clone()),
            }
        }
        Ok((flags, rest))
    }
    pub fn is_empty(&self) -> bool {
        self.contexts.is_empty() && self.values.is_empty() && !self.publish && !self.staged
    }
    fn require(&self, key: &str) -> Result<&str, String> {
        self.values
            .get(key)
            .map(String::as_str)
            .ok_or_else(|| format!("EUSAGE: --{key} is required"))
    }
    pub fn revocation(&self) -> Result<&str, String> {
        let id = self.require("id")?;
        if self.publish
            || self.staged
            || self.values.len() != 1
            || !self.contexts.is_empty()
            || matches!(id, "." | "..")
            || id.contains(['/', '\\', '%'])
        {
            return Err("Invalid trust revocation options".into());
        }
        Ok(id)
    }

    pub fn build(&self, provider: &str, pkg: &str, manifest: &Value) -> Result<Value, String> {
        let mut permissions = vec![];
        if self.publish {
            permissions.push("createPackage")
        }
        if self.staged {
            permissions.push("createStagedPackage")
        }
        if permissions.is_empty() {
            return Err(
                "At least one permission flag is required (--allow-publish, --allow-stage-publish)"
                    .into(),
            );
        }
        let mut claims = json!({});
        if provider == "circleci" {
            let fields = [
                "org-id",
                "project-id",
                "pipeline-definition-id",
                "vcs-origin",
            ];
            if self.values.keys().any(|k| !fields.contains(&k.as_str())) {
                return Err("Unexpected CircleCI option".into());
            }
            for key in fields {
                let value = self.require(key)?;
                if key == "vcs-origin" {
                    if !valid_entity(value, 3) {
                        return Err("Invalid CircleCI vcs-origin".into());
                    }
                } else {
                    super::super::stage::validate_uuid(value)
                        .map_err(|_| format!("{key} must be a valid UUID"))?;
                }
                claims[format!("oidc.circleci.com/{key}")] = value.into();
            }
            if !self.contexts.is_empty() {
                for id in &self.contexts {
                    super::super::stage::validate_uuid(id)
                        .map_err(|_| "context-id must be a valid UUID")?
                }
                claims["oidc.circleci.com/context-ids"] = json!(self.contexts);
            }
        } else {
            let github = provider == "github";
            let key = if github { "repository" } else { "project" };
            if !self.contexts.is_empty()
                || self
                    .values
                    .keys()
                    .any(|s| !["file", "environment", key].contains(&s.as_str()))
            {
                return Err("Unexpected provider option".into());
            }
            let file = self.require("file")?;
            if file.contains(['/', '\\']) || !(file.ends_with(".yml") || file.ends_with(".yaml")) {
                return Err("Expected a YAML filename without a directory".into());
            }
            let repository = &manifest["repository"];
            let entity = self
                .values
                .get(key)
                .cloned()
                .or_else(|| {
                    if manifest["name"] != pkg {
                        return None;
                    }
                    let git = modpkg_hosted_git_info::from_url(
                        repository.as_str().or_else(|| repository["url"].as_str())?,
                    )?;
                    if git.provider != provider {
                        return None;
                    }
                    Some(format!("{}/{}", git.user?, git.project))
                })
                .ok_or_else(|| format!("{key} must be specified or inferred from package.json"))?;
            if !valid_entity(&entity, 2) || github && entity.split('/').count() != 2 {
                return Err("Invalid provider repository".into());
            }
            claims = if github {
                json!({"repository":entity,"workflow_ref":{"file":file}})
            } else {
                json!({"project_path":entity,"ci_config_ref_uri":{"file":file}})
            };
            if let Some(env) = self.values.get("environment") {
                claims["environment"] = json!(env)
            }
        }
        Ok(json!({"type":provider,"claims":claims,"permissions":permissions}))
    }
}
fn valid_entity(entity: &str, minimum: usize) -> bool {
    entity.split('/').count() >= minimum
        && entity.split('/').all(|s| {
            !matches!(s, "" | "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        })
}
