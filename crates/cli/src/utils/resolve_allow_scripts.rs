//! Layer resolution from npm/cli lib/utils/resolve-allow-scripts.js.
use modpkg_config::{Config, Source};
use modpkg_npm_package_arg::{Kind, npa};
use modpkg_package_json::PackageJson;
use serde_json::{Map, Value};
use std::path::Path;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Project,
    Global,
    Exec,
}

const PROJECT_ERROR: &str = "EALLOWSCRIPTS: --allow-scripts is not allowed in project-scoped installs. Add the entries to the \"allowScripts\" field in package.json, or to .npmrc, instead.";
fn names(cfg: &Config, sources: &[Source]) -> Map<String, Value> {
    for source in sources {
        let policy: Map<_, _> = cfg
            .get_all_at(*source, "allow-scripts")
            .iter()
            .flat_map(|entry| entry.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| (s.to_owned(), Value::Bool(true)))
            .collect();
        if !policy.is_empty() {
            return policy;
        }
    }
    Map::new()
}
fn cli_policy(cfg: &Config) -> Map<String, Value> {
    names(cfg, &[Source::Cli, Source::Environment])
}
pub fn check_project(cfg: &Config) -> Result<(), String> {
    if !cli_policy(cfg).is_empty() {
        return Err(PROJECT_ERROR.into());
    }
    Ok(())
}
fn validate(
    mut policy: Map<String, Value>,
    label: &str,
    warn: &mut impl FnMut(String),
) -> Option<Value> {
    const TAG: &str = "dist-tag specs (@latest, @next, ...) are not allowed; use exact versions joined by \"||\", or the bare package name, instead";
    const RANGE: &str =
        "semver ranges (^, ~, >=, <) are not allowed; use exact versions joined by \"||\" instead";
    policy.retain(|key, _| {
        let Ok(spec) = npa(key, Path::new(".")) else {
            warn(format!("{label}: ignoring unparseable entry"));
            return false;
        };
        let reason = match spec.kind {
            Kind::Tag => TAG,
            Kind::Range
                if !matches!(spec.raw_spec.as_str(), "" | "*")
                    && !spec.fetch_spec.as_deref().is_some_and(|raw| {
                        raw.split("||")
                            .all(|s| modpkg_node_semver::valid(s.trim()).is_some())
                    }) =>
            {
                RANGE
            }
            _ => return true,
        };
        // Never echo arbitrary URLs or malformed input into diagnostic output.
        if spec.name.is_some()
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "@/-_.^~<>=* |+".contains(c))
        {
            warn(format!("{label}: ignoring {key:?} — {reason}"));
        } else {
            warn(format!("{label}: ignoring invalid entry — {reason}"));
        }
        false
    });
    (!policy.is_empty()).then_some(Value::Object(policy))
}

fn resolve(
    cfg: &Config,
    prefix: &Path,
    mode: Mode,
    mut warn: impl FnMut(String),
) -> Result<(Value, Option<&'static str>), String> {
    let cli = cli_policy(cfg);
    if mode == Mode::Project && !cli.is_empty() {
        return Err(PROJECT_ERROR.into());
    }
    let pkg = if mode == Mode::Project {
        PackageJson::load(prefix)
            .ok()
            .and_then(|pkg| pkg.content["allowScripts"].as_object().cloned())
            .unwrap_or_default()
    } else {
        Map::new()
    };
    let sources = [
        Source::Project,
        Source::User,
        Source::Global,
        Source::Builtin,
    ];
    let rc = names(
        cfg,
        if mode == Mode::Global {
            &sources[1..]
        } else {
            &sources
        },
    );
    let cli = validate(cli, "CLI flag", &mut warn);
    let pkg = validate(pkg, "package.json", &mut warn);
    let rc = validate(rc, ".npmrc", &mut warn);
    if let Some(policy) = cli {
        if rc.is_some() {
            warn(".npmrc allow-scripts setting is being ignored because --allow-scripts was passed on the command line".into());
        }
        return Ok((policy, Some("cli")));
    }
    if let Some(policy) = pkg {
        if rc.is_some() {
            warn(".npmrc allow-scripts setting is being ignored because package.json declares its own allowScripts field".into());
        }
        return Ok((policy, Some("package.json")));
    }
    Ok(match rc {
        Some(policy) => (policy, Some(".npmrc")),
        None => (Value::Null, None),
    })
}
pub fn project(cfg: &Config, root: &Path) -> Result<modpkg_arborist::Arborist, String> {
    let scripts = policy(cfg, root, Mode::Project)?;
    Ok(modpkg_arborist::Arborist::new(root).with_script_policy(scripts))
}

/// npm patch uses package.json approvals for strict review only. A known
/// decision satisfies review, but must not by itself trigger a build. Keep
/// missing and malformed decisions unreviewed and leave npmrc policy intact.
pub fn patch_policy(cfg: &Config, prefix: &Path) -> Result<Value, String> {
    let (mut policy, source) = resolve(cfg, prefix, Mode::Project, |message| {
        eprintln!("mod warn install-scripts {message}")
    })?;
    if source == Some("package.json")
        && let Some(entries) = policy.as_object_mut()
    {
        for value in entries.values_mut() {
            if value.as_bool() == Some(true) {
                *value = Value::Bool(false);
            }
        }
    }
    Ok(policy)
}

pub fn policy(cfg: &Config, prefix: &Path, mode: Mode) -> Result<Value, String> {
    resolve(cfg, prefix, mode, |message| {
        eprintln!("mod warn install-scripts {message}")
    })
    .map(|(policy, _)| policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{collections::BTreeMap, fs};

    fn check(
        mode: Mode,
        pkg: Value,
        rc: &str,
        cli: &str,
        env: &str,
        expected: Value,
        source: Option<&str>,
    ) -> Vec<String> {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("project");
        fs::create_dir(&prefix).unwrap();
        let home = tmp.path().to_str().unwrap();
        let mut environment = BTreeMap::from([
            ("HOME".into(), home.into()),
            ("USERPROFILE".into(), home.into()),
            ("PREFIX".into(), home.into()),
        ]);
        if !env.is_empty() {
            environment.insert("npm_config_allow_scripts".into(), env.into());
        }
        let mut flags = BTreeMap::new();
        if !cli.is_empty() {
            flags.insert("allow-scripts".into(), cli.into());
        }
        if mode == Mode::Global {
            flags.insert("global".into(), "true".into());
        }
        if !pkg.is_null() {
            let manifest = json!({"name":"root","workspaces":["packages/*"],"allowScripts":pkg});
            fs::write(prefix.join("package.json"), manifest.to_string()).unwrap();
        }
        let config = if mode == Mode::Global {
            tmp.path()
        } else {
            &prefix
        };
        if !rc.is_empty() {
            fs::write(config.join(".npmrc"), format!("allow-scripts = {rc}\n")).unwrap();
        }
        let cfg = Config::load_from(&prefix, &environment, &flags, None).unwrap();
        let mut warnings = vec![];
        let actual = resolve(&cfg, &prefix, mode, |m| warnings.push(m));
        if source == Some("error") {
            assert!(
                actual
                    .unwrap_err()
                    .contains("EALLOWSCRIPTS: --allow-scripts is not allowed")
            );
        } else {
            assert_eq!(actual.unwrap(), (expected, source));
        }
        warnings
    }
    #[test]
    fn no_policy() {
        check(Mode::Project, json!({}), "", "", "", Value::Null, None);
    }
    #[test]
    fn global_policy() {
        let pkg = json!({"sharp":true});
        check(
            Mode::Global,
            pkg.clone(),
            "",
            "canvas",
            "",
            json!({"canvas":true}),
            Some("cli"),
        );
        check(
            Mode::Global,
            pkg.clone(),
            "canvas",
            "",
            "",
            json!({"canvas":true}),
            Some(".npmrc"),
        );
        check(Mode::Global, pkg.clone(), "", "", "", Value::Null, None);
        check(
            Mode::Global,
            pkg,
            "other",
            "canvas",
            "sharp",
            json!({"canvas":true}),
            Some("cli"),
        );
    }
    #[test]
    fn project_policy() {
        let pkg = json!({"canvas":true,"core-js":false,"sharp@0.33.2":true});
        check(
            Mode::Project,
            pkg.clone(),
            "",
            "",
            "",
            pkg,
            Some("package.json"),
        );
        let pkg = json!({"sharp":true});
        check(
            Mode::Project,
            pkg.clone(),
            "",
            "canvas",
            "",
            Value::Null,
            Some("error"),
        );
        check(
            Mode::Project,
            json!({}),
            "",
            "",
            "canvas",
            Value::Null,
            Some("error"),
        );
        let warnings = check(
            Mode::Project,
            pkg.clone(),
            "canvas",
            "",
            "",
            pkg,
            Some("package.json"),
        );
        assert!(
            warnings[0]
                .contains(".npmrc allow-scripts setting is being ignored because package.json")
        );
    }
    #[test]
    fn npmrc_fallback() {
        check(
            Mode::Project,
            json!({}),
            "canvas, sharp",
            "",
            "",
            json!({"canvas":true,"sharp":true}),
            Some(".npmrc"),
        );
        for pkg in [json!({}), Value::Null] {
            check(
                Mode::Project,
                pkg,
                "canvas",
                "",
                "",
                json!({"canvas":true}),
                Some(".npmrc"),
            );
        }
    }
    #[test]
    fn exec_policy() {
        let warnings = check(
            Mode::Exec,
            json!({}),
            "canvas",
            "sharp",
            "",
            json!({"sharp":true}),
            Some("cli"),
        );
        assert!(
            warnings[0]
                .contains(".npmrc allow-scripts setting is being ignored because --allow-scripts")
        );
        let pkg = json!({"sharp":true});
        check(
            Mode::Exec,
            pkg.clone(),
            "canvas",
            "",
            "",
            json!({"canvas":true}),
            Some(".npmrc"),
        );
        check(
            Mode::Exec,
            pkg.clone(),
            "canvas",
            "lodash",
            "",
            json!({"lodash":true}),
            Some("cli"),
        );
        check(Mode::Exec, pkg, "", "", "", Value::Null, None);
    }
    #[test]
    fn forbidden_ranges() {
        let entries = json!({"sharp@^0.33.0":true,"canvas@~2.11.0":true,"core-js@>=3.0.0":true,"good@1.2.3":true,"also-good":true,"disjunction@1.0.0 || 2.0.0":true});
        let valid = json!({"good@1.2.3":true,"also-good":true,"disjunction@1.0.0 || 2.0.0":true});
        let warnings = check(
            Mode::Project,
            entries,
            "",
            "",
            "",
            valid,
            Some("package.json"),
        );
        assert_eq!(
            warnings
                .iter()
                .filter(|w| w.contains("semver ranges"))
                .count(),
            3
        );
        let warnings = check(
            Mode::Project,
            json!({}),
            "canvas, sharp@^0.33.0, lodash@4.17.21",
            "",
            "",
            json!({"canvas":true,"lodash@4.17.21":true}),
            Some(".npmrc"),
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("sharp@^0.33.0") && w.contains("semver ranges"))
        );
        check(
            Mode::Project,
            json!({"sharp@^0.33.0":true}),
            "",
            "",
            "",
            Value::Null,
            None,
        );
    }
    #[test]
    fn dist_tags() {
        let warnings = check(
            Mode::Project,
            json!({"sharp@latest":true,"canvas@next":true,"good@1.2.3":true}),
            "",
            "",
            "",
            json!({"good@1.2.3":true}),
            Some("package.json"),
        );
        assert_eq!(
            warnings
                .iter()
                .filter(|w| w.contains("dist-tag specs"))
                .count(),
            2
        );
    }
    #[test]
    fn unparseable_entries() {
        let warnings = check(
            Mode::Project,
            json!({"@@@invalid@@@":true,"good":true}),
            "",
            "",
            "",
            json!({"good":true}),
            Some("package.json"),
        );
        assert!(warnings[0].contains("unparseable"));
    }
    #[test]
    fn prefix_policy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let member = root.join("packages/sub");
        fs::create_dir_all(&member).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","workspaces":["packages/*"],"allowScripts":{"sharp":true}}"#,
        )
        .unwrap();
        fs::write(member.join("package.json"), r#"{"name":"sub"}"#).unwrap();
        let (_, prefix) = Config::workspace_parent(&member, None).unwrap().unwrap();
        let mut env = BTreeMap::new();
        for key in ["HOME", "USERPROFILE", "PREFIX"] {
            env.insert(key.to_owned(), root.to_string_lossy().into_owned());
        }
        let cfg = Config::load_from(&prefix, &env, &BTreeMap::new(), None).unwrap();
        assert_eq!(
            resolve(&cfg, &prefix, Mode::Project, |_| {}).unwrap(),
            (json!({"sharp":true}), Some("package.json"))
        );
    }
}
