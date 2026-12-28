//! Provider-specific claims from npm/cli lib/commands/trust.
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Flags {
    pub yes: Option<bool>,
    publish: bool,
    staged: bool,
    pub(super) values: BTreeMap<String, String>,
    contexts: Vec<String>,
}

impl Flags {
    pub fn parse(args: &[String]) -> Result<(Self, Vec<String>), String> {
        use crate::base_cmd::flags::{Definition, parse};
        let parsed = parse(
            &[
                Definition {
                    key: "repository",
                    aliases: &["repo"],
                    ..Default::default()
                },
                Definition {
                    key: "environment",
                    aliases: &["env"],
                    ..Default::default()
                },
                Definition {
                    key: "id",
                    ..Default::default()
                },
            ],
            args,
        )?;
        let mut flags = Self {
            values: parsed
                .values
                .into_iter()
                .filter_map(|(key, v)| v.map(|value| (key.to_owned(), value)))
                .collect(),
            ..Default::default()
        };
        let mut rest = vec![];
        let mut iter = parsed.rest.iter();
        while let Some(arg) = iter.next() {
            let (key, value) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
            match key {
                "--yes" | "-y" => {
                    flags.yes = Some(match value {
                        None | Some("true") => true,
                        Some("false") => false,
                        _ => return Err("EUSAGE: invalid --yes value".into()),
                    })
                }
                "--no-yes" if value.is_none() => flags.yes = Some(false),
                "--allow-publish" if value.is_none() => flags.publish = true,
                "--allow-stage-publish" | "--allow-staged-publish" if value.is_none() => {
                    flags.staged = true
                }
                "--file"
                | "--project"
                | "--org-id"
                | "--project-id"
                | "--pipeline-definition-id"
                | "--vcs-origin"
                | "--context-id" => {
                    let value = value
                        .or_else(|| iter.next().map(String::as_str))
                        .filter(|s| {
                            !s.trim().is_empty()
                                && !s.starts_with('-')
                                && !s.chars().any(char::is_control)
                        })
                        .ok_or("EUSAGE: missing trust option value")?;
                    let key = &key[2..];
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
        let id = self.require("id").map_err(
            |_| "ID of the trusted relationship to revoke must be specified with the --id option",
        )?;
        if self.publish
            || self.staged
            || self.values.len() != 1
            || !self.contexts.is_empty()
            || id.split('/').any(|part| matches!(part, "" | "." | ".."))
            || id.contains(['\\', '%'])
            || id.chars().any(char::is_control)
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
                    if value.contains("://") {
                        return Err("vcs-origin must not include a scheme".into());
                    }
                    if !valid_entity(value, 3) {
                        return Err("vcs-origin must be in format 'provider/owner/repo'".into());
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
            let label = if github {
                "GitHub Actions Workflow"
            } else {
                "GitLab CI/CD Pipeline"
            };
            let provider_entity = if github {
                "GitHub repository"
            } else {
                "GitLab project"
            };
            let file = self
                .values
                .get("file")
                .ok_or_else(|| format!("{label} must be specified with the file option"))?;
            if !(file.ends_with(".yml") || file.ends_with(".yaml")) {
                return Err(format!("{label} must end in .yml or .yaml"));
            }
            if file.contains(['/', '\\']) {
                return Err(format!("{label} must be just a file not a path"));
            }
            let repo = &manifest["repository"];
            let matched = manifest["name"] == pkg;
            let git = repo
                .as_str()
                .or_else(|| repo["url"].as_str())
                .filter(|_| matched)
                .and_then(modpkg_hosted_git_info::from_url);
            let supplied = self.values.get(key);
            let mut inferred = None;
            if let Some(git) = git {
                if git.provider != provider {
                    let warning = format!("Repository in package.json is not a {provider_entity}");
                    if supplied.is_none() {
                        return Err(warning);
                    }
                    eprintln!("mod warn trust {warning}");
                } else if let Some(owner) = git.user {
                    let name = format!("{owner}/{}", git.project);
                    if let Some(other) = supplied.filter(|s| **s != name)
                        && valid_entity(&name, 2)
                    {
                        eprintln!(
                            "mod warn trust Repository in package.json ({name}) differs from provided {provider_entity} ({other})"
                        );
                    }
                    inferred = Some(name);
                }
            }
            let entity = supplied.cloned().or(inferred).ok_or_else(|| {
                let message = format!("{provider_entity} must be specified with {key} option");
                if matched {
                    format!("{message} or inferred from the package.json repository field")
                } else {
                    message
                }
            })?;
            if !valid_entity(&entity, 2) || github && entity.split('/').count() != 2 {
                let format = if github {
                    "owner/repository"
                } else {
                    "group/project or group/subgroup/project"
                };
                return Err(format!(
                    "{provider_entity} must be specified in the format {format}"
                ));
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
