//! npm/cli workspaces/libnpmpublish/lib/provenance.js. Signing services
//! receive only this statement, never a serialization of the environment.
use super::{Archive, Value, json, package_digest, package_purl};

#[derive(Clone, Copy)]
pub enum Build {
    Github,
    Gitlab,
}

type Read<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Produce the in-toto payload for the exact packed archive.
pub fn statement(
    archive: &Archive,
    build: Build,
    read: impl Fn(&str) -> Option<String>,
) -> Result<Vec<u8>, String> {
    let subject = json!([{
        "name": package_purl(&archive.contents)?,
        "digest": {"sha512": package_digest(&archive.contents)?}
    }]);
    let (version, predicate_type, mut predicate) = match build {
        Build::Github => ("v1", "v1", github(&read)?),
        Build::Gitlab => ("v0.1", "v0.2", gitlab(&read)?),
    };
    // JSON.stringify omits object properties with undefined values.
    omit_missing(&mut predicate);
    serde_json::to_vec(&json!({
        "_type": format!("https://in-toto.io/Statement/{version}"),
        "subject":subject,
        "predicateType": format!("https://slsa.dev/provenance/{predicate_type}"),
        "predicate":predicate,
    }))
    .map_err(|_| "Invalid provenance statement".into())
}

fn omit_missing(value: &mut Value) {
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
        for item in fields.values_mut() {
            omit_missing(item);
        }
    }
}

fn required(read: Read<'_>, key: &str) -> Result<String, String> {
    read(key)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("EUSAGE: missing {key}"))
}

fn github(read: Read<'_>) -> Result<Value, String> {
    let repo = required(read, "GITHUB_REPOSITORY")?;
    let server = required(read, "GITHUB_SERVER_URL")?;
    let repository = format!("{server}/{repo}");
    let workflow = required(read, "GITHUB_WORKFLOW_REF")?;
    let relative = workflow
        .strip_prefix(&format!("{repo}/"))
        .unwrap_or(&workflow);
    let (path, reference) = relative
        .split_once('@')
        .ok_or("EUSAGE: invalid GITHUB_WORKFLOW_REF")?;
    let git_ref = required(read, "GITHUB_REF")?;
    let sha = required(read, "GITHUB_SHA")?;
    let runner = required(read, "RUNNER_ENVIRONMENT")?;
    let id = required(read, "GITHUB_RUN_ID")?;
    let attempt = required(read, "GITHUB_RUN_ATTEMPT")?;
    Ok(json!({
        "buildDefinition":{
            "buildType":"https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1",
            "externalParameters":{"workflow":{"ref":reference,"repository":repository,"path":path}},
            "internalParameters":{"github":{
                "event_name":read("GITHUB_EVENT_NAME"),
                "repository_id":read("GITHUB_REPOSITORY_ID"),
                "repository_owner_id":read("GITHUB_REPOSITORY_OWNER_ID")
            }},
            "resolvedDependencies":[{
                "uri":format!("git+{repository}@{git_ref}"),"digest":{"gitCommit":sha}
            }]
        },
        "runDetails":{
            "builder":{"id":format!("https://github.com/actions/runner/{runner}")},
            "metadata":{"invocationId":format!("{repository}/actions/runs/{id}/attempts/{attempt}")}
        }
    }))
}

const PARAMETERS: &[&str] = &[
    "CI",
    "CI_API_GRAPHQL_URL",
    "CI_API_V4_URL",
    "CI_BUILD_BEFORE_SHA",
    "CI_BUILD_ID",
    "CI_BUILD_NAME",
    "CI_BUILD_REF",
    "CI_BUILD_REF_NAME",
    "CI_BUILD_REF_SLUG",
    "CI_BUILD_STAGE",
    "CI_COMMIT_BEFORE_SHA",
    "CI_COMMIT_BRANCH",
    "CI_COMMIT_REF_NAME",
    "CI_COMMIT_REF_PROTECTED",
    "CI_COMMIT_REF_SLUG",
    "CI_COMMIT_SHA",
    "CI_COMMIT_SHORT_SHA",
    "CI_COMMIT_TIMESTAMP",
    "CI_COMMIT_TITLE",
    "CI_CONFIG_PATH",
    "CI_DEFAULT_BRANCH",
    "CI_DEPENDENCY_PROXY_DIRECT_GROUP_IMAGE_PREFIX",
    "CI_DEPENDENCY_PROXY_GROUP_IMAGE_PREFIX",
    "CI_DEPENDENCY_PROXY_SERVER",
    "CI_DEPENDENCY_PROXY_USER",
    "CI_JOB_ID",
    "CI_JOB_NAME",
    "CI_JOB_NAME_SLUG",
    "CI_JOB_STAGE",
    "CI_JOB_STARTED_AT",
    "CI_JOB_URL",
    "CI_NODE_TOTAL",
    "CI_PAGES_DOMAIN",
    "CI_PAGES_URL",
    "CI_PIPELINE_CREATED_AT",
    "CI_PIPELINE_ID",
    "CI_PIPELINE_IID",
    "CI_PIPELINE_SOURCE",
    "CI_PIPELINE_URL",
    "CI_PROJECT_CLASSIFICATION_LABEL",
    "CI_PROJECT_DESCRIPTION",
    "CI_PROJECT_ID",
    "CI_PROJECT_NAME",
    "CI_PROJECT_NAMESPACE",
    "CI_PROJECT_NAMESPACE_ID",
    "CI_PROJECT_PATH",
    "CI_PROJECT_PATH_SLUG",
    "CI_PROJECT_REPOSITORY_LANGUAGES",
    "CI_PROJECT_ROOT_NAMESPACE",
    "CI_PROJECT_TITLE",
    "CI_PROJECT_URL",
    "CI_PROJECT_VISIBILITY",
    "CI_REGISTRY",
    "CI_REGISTRY_IMAGE",
    "CI_REGISTRY_USER",
    "CI_RUNNER_DESCRIPTION",
    "CI_RUNNER_ID",
    "CI_RUNNER_TAGS",
    "CI_SERVER_HOST",
    "CI_SERVER_NAME",
    "CI_SERVER_PORT",
    "CI_SERVER_PROTOCOL",
    "CI_SERVER_REVISION",
    "CI_SERVER_SHELL_SSH_HOST",
    "CI_SERVER_SHELL_SSH_PORT",
    "CI_SERVER_URL",
    "CI_SERVER_VERSION",
    "CI_SERVER_VERSION_MAJOR",
    "CI_SERVER_VERSION_MINOR",
    "CI_SERVER_VERSION_PATCH",
    "CI_TEMPLATE_REGISTRY_HOST",
    "GITLAB_CI",
    "GITLAB_FEATURES",
    "GITLAB_USER_ID",
    "GITLAB_USER_LOGIN",
    "RUNNER_GENERATE_ARTIFACTS_METADATA",
];

fn gitlab(read: Read<'_>) -> Result<Value, String> {
    let parameters = PARAMETERS
        .iter()
        .filter_map(|&key| Some((key.to_owned(), Value::String(read(key)?))))
        .collect::<serde_json::Map<_, _>>();
    let repo = required(read, "CI_PROJECT_URL")?;
    let runner = required(read, "CI_RUNNER_ID")?;
    let sha = required(read, "CI_COMMIT_SHA")?;
    let source = format!("git+{repo}");
    Ok(json!({
        "buildType":"https://github.com/npm/cli/gitlab/v0alpha1",
        "builder":{"id":format!("{repo}/-/runners/{runner}")},
        "invocation":{
            "configSource":{"uri":source,"digest":{"sha1":sha},"entryPoint":read("CI_JOB_NAME")},
            "parameters":parameters,
            "environment":{
                "name":read("CI_RUNNER_DESCRIPTION"),
                "architecture":read("CI_RUNNER_EXECUTABLE_ARCH"),
                "server":read("CI_SERVER_URL"),
                "project":read("CI_PROJECT_PATH"),
                "job":{"id":read("CI_JOB_ID")},
                "pipeline":{"id":read("CI_PIPELINE_ID"),"ref":read("CI_CONFIG_PATH")}
            }
        },
        "metadata":{
            "buildInvocationId":read("CI_JOB_URL").unwrap_or_else(||"undefined".into()),
            "completeness":{"parameters":true,"environment":true,"materials":false},
            "reproducible":false
        },
        "materials":[{"uri":source,"digest":{"sha1":sha}}]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_tarball;
    use std::path::Path;

    fn payload(build: Build, inputs: &[(&str, &str)]) -> Value {
        let archive = read_tarball(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/npmcli-libnpmpublish-test-1.0.0.tgz"),
        )
        .unwrap();
        let bytes = statement(&archive, build, |key| {
            assert!(!key.contains("TOKEN") && !key.contains("PASSWORD"));
            inputs
                .iter()
                .find_map(|(name, value)| (*name == key).then(|| (*value).to_owned()))
        })
        .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value["subject"],
            json!([{
                "name":"pkg:npm/%40npmcli/libnpmpublish-test@1.0.0",
                "digest":{"sha512":"ba5d2ecfa66724e1fafe473489339464a86ef4b5c69718ad94731f311b2d60578a83134b3393af9828aef83dc5edb19126a8aeda55253c31ec1909cbfd48f66f"}
            }])
        );
        value
    }

    // workspaces/libnpmpublish/test/publish.js:414
    #[test]
    fn github_build_definition_preserves_tags_containing_at() {
        let input = [
            ("GITHUB_REPOSITORY", "github/foo"),
            ("GITHUB_SERVER_URL", "https://github.com"),
            (
                "GITHUB_WORKFLOW_REF",
                "github/foo/.github/workflows/publish.yml@refs/tags/pkg@1.0.0",
            ),
            ("GITHUB_REF", "refs/tags/pkg@1.0.0"),
            ("GITHUB_SHA", "deadbeef"),
            ("GITHUB_RUN_ID", "123456"),
            ("GITHUB_RUN_ATTEMPT", "1"),
            ("RUNNER_ENVIRONMENT", "github-hosted"),
        ];
        let value = payload(Build::Github, &input);
        assert_eq!(value["_type"], "https://in-toto.io/Statement/v1");
        assert_eq!(value["predicateType"], "https://slsa.dev/provenance/v1");
        assert_eq!(
            value["predicate"],
            json!({
                "buildDefinition":{
                    "buildType":"https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1",
                    "externalParameters":{"workflow":{
                        "ref":"refs/tags/pkg@1.0.0",
                        "repository":"https://github.com/github/foo",
                        "path":".github/workflows/publish.yml"
                    }},
                    "internalParameters":{"github":{}},
                    "resolvedDependencies":[{
                        "uri":"git+https://github.com/github/foo@refs/tags/pkg@1.0.0",
                        "digest":{"gitCommit":"deadbeef"}
                    }]
                },
                "runDetails":{
                    "builder":{"id":"https://github.com/actions/runner/github-hosted"},
                    "metadata":{"invocationId":"https://github.com/github/foo/actions/runs/123456/attempts/1"}
                }
            })
        );
    }

    // workspaces/libnpmpublish/test/publish.js:1019
    #[test]
    fn gitlab_build_uses_only_pinned_parameters() {
        let input = [
            ("CI", "true"),
            ("GITLAB_CI", "true"),
            ("CI_RUNNER_ID", "1"),
            ("CI_PROJECT_URL", "https://gitlab.com/gitlab/foo"),
            ("CI_COMMIT_SHA", "deadbeef"),
            ("CI_JOB_NAME", "job"),
            ("CI_JOB_TOKEN", "not-for-provenance"),
        ];
        let value = payload(Build::Gitlab, &input);
        assert_eq!(value["_type"], "https://in-toto.io/Statement/v0.1");
        assert_eq!(value["predicateType"], "https://slsa.dev/provenance/v0.2");
        assert_eq!(
            value["predicate"],
            json!({
                "buildType":"https://github.com/npm/cli/gitlab/v0alpha1",
                "builder":{"id":"https://gitlab.com/gitlab/foo/-/runners/1"},
                "invocation":{
                    "configSource":{"uri":"git+https://gitlab.com/gitlab/foo","digest":{"sha1":"deadbeef"},"entryPoint":"job"},
                    "parameters":{"CI":"true","GITLAB_CI":"true","CI_RUNNER_ID":"1","CI_PROJECT_URL":"https://gitlab.com/gitlab/foo","CI_COMMIT_SHA":"deadbeef","CI_JOB_NAME":"job"},
                    "environment":{"job":{},"pipeline":{}}
                },
                "metadata":{"buildInvocationId":"undefined","completeness":{"parameters":true,"environment":true,"materials":false},"reproducible":false},
                "materials":[{"uri":"git+https://gitlab.com/gitlab/foo","digest":{"sha1":"deadbeef"}}]
            })
        );
    }
}
