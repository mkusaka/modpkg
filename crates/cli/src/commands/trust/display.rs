//! Human-readable trusted publisher options, npm/cli lib/trust-cmd.js.
use super::*;
use std::io::{self, Write};

pub(super) const NPM_FRONTEND: &str = "https://www.npmjs.com";

pub(super) fn confirm(yes: Option<bool>) -> Result<(), String> {
    let accepted = if let Some(choice) = yes {
        choice
    } else {
        eprint!("Do you want to proceed? (y/N) ");
        io::stderr().flush().map_err(|e| e.to_string())?;
        let mut answer = String::new();
        io::stdin()
            .read_line(&mut answer)
            .map_err(|e| e.to_string())?;
        matches!(
            answer
                .trim_end_matches(['\r', '\n'])
                .to_ascii_lowercase()
                .as_str(),
            "y" | "yes"
        )
    };
    accepted
        .then_some(())
        .ok_or_else(|| "User cancelled operation".into())
}

fn permissions(value: &Value) -> Option<String> {
    let labels = value
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|p| match p {
            "createPackage" => "publish",
            "createStagedPackage" => "stage publish",
            _ => p,
        })
        .collect::<Vec<_>>();
    (!labels.is_empty()).then(|| labels.join(", "))
}

pub(super) fn render(values: &Value, inferred: &[&str], urls: &Value) -> String {
    let Some(values) = values.as_object() else {
        return String::new();
    };
    let mut lines = Vec::new();
    let mut links = Vec::new();
    for (key, value) in values {
        if key == "permissions" {
            continue;
        }
        if !value.is_null() {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Array(items) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(","),
                _ => value.to_string(),
            };
            let tag = if inferred.contains(&key.as_str()) {
                " (from package.json)"
            } else {
                ""
            };
            lines.push(format!("{key}: {text}{tag}"));
        }
        if let Some(link) = urls[key].as_str().filter(|s| !s.is_empty()) {
            links.push(link)
        }
    }
    if let Some(labels) = values.get("permissions").and_then(permissions) {
        lines.push(format!("permissions: {labels}"));
    }
    if !links.is_empty() {
        lines.push(String::new());
        lines.push(links.join("\n"))
    }
    lines.join("\n")
}

fn vcs_origin_url(origin: Option<&str>) -> Option<String> {
    origin.map(|value| format!("https://{value}"))
}

#[test]
fn circleci_origin_url() {
    for origin in ["github.com/npm/cli", "bitbucket.org/owner/repo"] {
        assert_eq!(
            vcs_origin_url(Some(origin)),
            Some(format!("https://{origin}"))
        );
    }
    assert_eq!(vcs_origin_url(None), None);
}

pub(super) fn preview(
    policy: &Value,
    pkg: &str,
    from_manifest: bool,
    flags: &policy::Flags,
    default_registry: bool,
    json: bool,
) {
    let (provider, entity, key, base, workflow) = match policy["type"].as_str() {
        Some("github") => (
            "GitHub Actions",
            "GitHub repository",
            "repository",
            "https://github.com",
            "blob/HEAD/.github/workflows",
        ),
        Some("gitlab") => (
            "GitLab CI/CD",
            "GitLab project",
            "project",
            "https://gitlab.com",
            "-/blob/HEAD",
        ),
        _ => ("CircleCI", "CircleCI pipeline", "", "", ""),
    };
    let mut values = json!({"package":pkg});
    for (k, v) in body_to_options(policy).as_object().unwrap() {
        if k != "type" {
            values[k] = v.clone()
        }
    }
    if json {
        println!("{values:#}");
        return;
    }
    let mut inferred = vec![];
    if from_manifest {
        inferred.push("package")
    }
    let mut urls = json!({});
    if default_registry {
        urls["package"] = format!("{NPM_FRONTEND}/package/{pkg}").into()
    }
    if let Some(url) = vcs_origin_url(values["vcsOrigin"].as_str()) {
        urls["vcsOrigin"] = url.into();
    }
    if let Some(repo) = values[key].as_str() {
        if !flags.values.contains_key(key) {
            inferred.push(key)
        }
        urls[key] = format!("{base}/{repo}").into();
        if let Some(file) = values["file"].as_str() {
            let mut url = url::Url::parse(&format!("{base}/{repo}/{workflow}/")).unwrap();
            url.path_segments_mut().unwrap().pop_if_empty().push(file);
            urls["file"] = url.to_string().into();
        }
    }
    println!(
        "Establishing trust between {pkg} package and {provider}\nAnyone with {entity} write access can publish to {pkg}\nTwo-factor authentication is required for this operation\n"
    );
    println!("{}", render(&values, &inferred, &urls));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_fields() {
        assert_eq!(
            body_to_options(&json!({"id":"test-id","type":"test-type","other":"ignored"})),
            json!({"type":"test-type","id":"test-id"})
        );
        assert_eq!(body_to_options(&json!({})), json!({}));
        assert_eq!(NPM_FRONTEND, "https://www.npmjs.com");
        assert_eq!(
            permissions(&json!(["unknownPermission"])).as_deref(),
            Some("unknownPermission")
        );
    }

    #[test]
    fn option_display() {
        assert_eq!(render(&Value::Null, &[], &Value::Null), "");
        assert_eq!(
            render(
                &json!({"key":false,"empty":"","zero":0,"nil":null}),
                &[],
                &Value::Null
            ),
            "key: false\nempty: \nzero: 0"
        );
        let values =
            json!({"package":"@npmcli/test-package","file":"workflow.yml","repository":"npm/cli"});
        let urls = json!({"package":"https://www.npmjs.com/package/@npmcli/test-package","repository":"https://github.com/npm/cli","file":null});
        let plain = "package: @npmcli/test-package\nfile: workflow.yml\nrepository: npm/cli";
        assert_eq!(render(&values, &[], &Value::Null), plain);
        assert_eq!(
            render(
                &values,
                &[],
                &json!({"package":null,"file":null,"repository":null})
            ),
            plain
        );
        assert_eq!(
            render(&values, &["package", "repository"], &urls),
            "package: @npmcli/test-package (from package.json)\nfile: workflow.yml\nrepository: npm/cli (from package.json)\n\nhttps://www.npmjs.com/package/@npmcli/test-package\nhttps://github.com/npm/cli"
        );
    }
}
