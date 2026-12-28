//! npm/cli lib/commands/unpublish.js. Registry changes require explicit CLI selection.
use modpkg_npm_package_arg::{Kind, npa, resolve};
use modpkg_package_json::PackageJson;
use serde_json::Value;

// npm flattens matching publishConfig entries over project settings but
// never over a CLI flag for the same key. A scope-specific registry is a
// different key from the generic --registry, and takes precedence over it.
fn selected_registry<'a>(
    name: &str,
    manifest: &'a Value,
    cfg: &'a modpkg_config::Config,
) -> Result<&'a str, String> {
    let settings = (manifest["name"] == name).then(|| &manifest["publishConfig"]);
    let setting = |key: &str| -> Result<Option<&'a str>, String> {
        if cfg.source(key) != Some(modpkg_config::Source::Cli)
            && let Some(value) = settings.and_then(|data| data.get(key))
        {
            return value
                .as_str()
                .map(Some)
                .ok_or_else(|| "EREGISTRY: invalid publishConfig registry".into());
        }
        Ok(cfg.get(key))
    };
    let scope = name
        .strip_prefix('@')
        .and_then(|s| s.split_once('/'))
        .map(|(scope, _)| scope)
        .or_else(|| cfg.get("scope").map(|s| s.trim_start_matches('@')));
    if let Some(scope) = scope
        && let Some(registry) = setting(&format!("@{scope}:registry"))?
    {
        return Ok(registry);
    }
    Ok(setting("registry")?.unwrap_or_else(|| cfg.registry_for(name)))
}

fn validate_spec(spec: &modpkg_npm_package_arg::PackageSpec, force: bool) -> Result<(), String> {
    if spec.kind != Kind::Version && spec.raw_spec != "*" {
        return Err("EUSAGE: Can only unpublish a single version, or the entire project. Tags and ranges are not supported.".into());
    }
    if spec.raw_spec == "*" && !force {
        return Err(
            "EUSAGE: Refusing to delete entire project. Run with --force to do this.".into(),
        );
    }
    Ok(())
}

pub fn unpublish(args: &[String]) -> Result<(), String> {
    let selection = super::workspaces::select(args)?;
    let mut force = false;
    let mut silent = false;
    let mut rest = vec![];
    for a in selection.args {
        match a.as_str() {
            "--force" | "-f" => force = true,
            "--silent" | "-s" => silent = true,
            _ => rest.push(a),
        }
    }
    let (cfg, args) = super::config::parse_options(&rest)?;
    let dry = match cfg.get("dry-run") {
        Some("true") => true,
        None | Some("false") => false,
        _ => return Err("EUSAGE: invalid dry-run setting".into()),
    };
    if !dry
        && rest
            .iter()
            .any(|a| matches!(a.as_str(), "--dry-run" | "--dry-run=true"))
    {
        return Err("EUSAGE: conflicting dry-run options".into());
    }
    silent |= cfg.get("loglevel") == Some("silent");
    if args.len() > 1 {
        return Err("EUSAGE: mod unpublish [package-spec] (--dry-run | --registry url)".into());
    }
    let workspace = selection
        .workspace_prefix
        .as_ref()
        .map(|p| p.canonicalize())
        .transpose()
        .map_err(|e| e.to_string())?;
    let warn = !silent && cfg.get("loglevel") != Some("error");
    if warn && force {
        eprintln!("mod warn using --force Recommended protections disabled.");
    }
    let mut diagnostics = modpkg_config::Diagnostics::default();
    let mut plans = Vec::new();
    for (member, path) in selection.targets {
        if path.join("package.json").is_symlink() {
            return Err("Refusing symlinked package.json".into());
        }
        if let Some(prefix) = &workspace
            && !path
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(prefix)
        {
            return Err("Refusing workspace outside project".into());
        }
        // npm validates explicit requests before loading local publishConfig.
        let explicit = if let Some(raw) = args.first() {
            let spec = npa(raw, &path).map_err(|e| e.to_string())?;
            validate_spec(&spec, force)?;
            Some(spec)
        } else {
            None
        };
        let manifest = if path
            .join("package.json")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            PackageJson::load(&path)
                .map_err(|e| {
                    if let Some(reason) = e.strip_prefix("EJSONPARSE:") {
                        format!("EJSONPARSE: Invalid package.json:{reason}")
                    } else {
                        e
                    }
                })?
                .content
        } else {
            Value::Null
        };
        let spec = if let Some(spec) = explicit {
            spec
        } else {
            let name = manifest["name"]
                .as_str()
                .ok_or("EUSAGE: missing package name")?;
            let spec = resolve(
                Some(name),
                manifest["version"].as_str().unwrap_or("*"),
                &path,
            )
            .map_err(|e| e.to_string())?;
            validate_spec(&spec, force)?;
            spec
        };
        let name = spec.name.as_deref().ok_or("EUSAGE: missing package name")?;
        if !dry {
            if cfg.source("registry") != Some(modpkg_config::Source::Cli)
                || cfg.interpolated("registry")
            {
                return Err("ENOTSUP: use --dry-run or specify --registry".into());
            }
            if let Some(member) = member {
                if !force
                    || !args.is_empty()
                    || member != name
                    || manifest["name"] != name
                    || spec.kind != Kind::Version
                {
                    return Err("EUSAGE: workspace unpublish requires --force, exact member versions and no package argument".into());
                }
                if cfg.registry_for(name).trim_end_matches('/')
                    != cfg
                        .get("registry")
                        .unwrap_or_default()
                        .trim_end_matches('/')
                {
                    return Err(
                        "EREGISTRY: workspace scope does not match explicit registry".into(),
                    );
                }
            }
        }
        if warn
            && manifest["name"] == name
            && let Some(settings) = manifest["publishConfig"].as_object()
        {
            for key in settings.keys().filter(|key| {
                cfg.source(key) != Some(modpkg_config::Source::Cli)
                    && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            }) {
                diagnostics.check_unknown(modpkg_config::Origin::PublishConfig, key);
            }
        }
        let registry = selected_registry(name, &manifest, &cfg)?;
        let registry = if dry {
            registry
        } else {
            let raw = cfg.get("registry").ok_or("Missing registry")?;
            if manifest["name"] == name
                && let Some(other) = manifest["publishConfig"].get("registry")
                && other.as_str().map(|s| s.trim_end_matches('/'))
                    != Some(raw.trim_end_matches('/'))
            {
                return Err(
                    "EREGISTRY: publishConfig registry does not match explicit registry".into(),
                );
            }
            if registry.trim_end_matches('/') != raw.trim_end_matches('/') {
                return Err("EREGISTRY: selected scope does not match explicit registry".into());
            }
            raw
        };
        plans.push((spec, registry.to_owned()));
    }
    for warning in diagnostics.take_warnings() {
        eprintln!("mod warn unpublish {warning}");
    }
    let prepared = plans
        .iter()
        .map(|(spec, registry)| {
            let workspace_plan = (!dry && workspace.is_some())
                .then(|| {
                    modpkg_libnpmpublish::WorkspaceUnpublish::prepare(spec, registry, &cfg, force)
                })
                .transpose()?;
            Ok::<_, String>((spec, registry, workspace_plan))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for (spec, registry, workspace_plan) in prepared {
        let name = spec.name.as_deref().ok_or("EUSAGE: missing package name")?;
        let count = if let Some(plan) = workspace_plan {
            plan.execute()?
        } else {
            modpkg_libnpmpublish::unpublish(spec, registry, &cfg, force, dry)?
        };
        if !silent {
            if count == 1 || spec.kind != Kind::Version {
                println!("- {name}")
            } else {
                println!("- {name}@{}", spec.raw_spec)
            }
        }
    }
    Ok(())
}

/// Shell completion must never start an account lookup by default.
pub(super) fn completion(previous: usize, prefix: &str) -> Result<Vec<String>, String> {
    if previous > 0 || std::env::var("MOD_REGISTRY_COMPLETION").as_deref() != Ok("1") {
        return Ok(Vec::new());
    }
    let (cfg, _) = super::config::parse_options(&[])?;
    if cfg.offline() || cfg.source("registry") == Some(modpkg_config::Source::Project) {
        return Ok(Vec::new());
    }
    complete_with(
        prefix,
        || super::whoami::identity(&cfg),
        |owner| super::access::get_packages(&cfg, owner),
        |escaped| {
            let registry = cfg.get("registry").ok_or("Invalid registry")?;
            let mut target = super::ping::endpoint(registry, escaped)?;
            target.set_query(Some("write=true"));
            super::access::read(&cfg, &target)
        },
    )
}

fn complete_with(
    prefix: &str,
    identity: impl FnOnce() -> Result<String, String>,
    packages: impl FnOnce(&str) -> Result<Value, String>,
    packument: impl FnOnce(&str) -> Result<Value, String>,
) -> Result<Vec<String>, String> {
    let Ok(owner) = identity() else {
        return Ok(Vec::new());
    };
    if owner.is_empty() {
        return Ok(Vec::new());
    }
    let access = packages(&owner)?;
    let entries = access.as_object().ok_or("Invalid package permissions")?;
    let partial = prefix
        .char_indices()
        .skip(1)
        .find(|(_, c)| *c == '@')
        .map_or(prefix, |(end, _)| &prefix[..end]);
    let names: Vec<_> = entries
        .keys()
        .filter(|name| name.starts_with(partial) && !name.starts_with('-'))
        .cloned()
        .collect();
    let [name] = names.as_slice() else {
        return Ok(names);
    };
    if prefix.is_empty() {
        return Ok(names);
    }
    let spec = resolve(Some(name), "*", std::path::Path::new(".")).map_err(|e| e.to_string())?;
    let escaped = spec.escaped_name.ok_or("Invalid package name")?;
    let data = packument(&escaped)?;
    let versions: Vec<_> = data["versions"]
        .as_object()
        .into_iter()
        .flat_map(|versions| versions.keys())
        .filter(|v| modpkg_node_semver::SemVer::parse(v).is_ok())
        .map(|v| format!("{name}@{v}"))
        .collect();
    Ok(if versions.is_empty() { names } else { versions })
}

#[cfg(test)]
mod completion_tests {
    use super::*;
    use serde_json::json;

    fn available(prefix: &str, names: Value, versions: Option<Value>) -> Vec<String> {
        let mut called = false;
        let expected = versions.is_some();
        let candidates = complete_with(
            prefix,
            || Ok("fixture".into()),
            |owner| {
                assert_eq!(owner, "fixture");
                Ok(names)
            },
            |escaped| {
                called = true;
                assert_eq!(escaped, "test-package");
                Ok(json!({"versions":versions.unwrap()}))
            },
        )
        .unwrap();
        assert_eq!(called, expected);
        candidates
    }

    #[test]
    fn version_candidates() {
        let names = json!({"test-package":"write"});
        let versions = json!({"1.0.0":{},"1.0.1":{}});
        assert_eq!(
            available("test-package", names.clone(), Some(versions)),
            ["test-package@1.0.0", "test-package@1.0.1"]
        );
        assert_eq!(
            available("test-package", names, Some(json!({}))),
            ["test-package"]
        );
    }

    #[test]
    fn name_candidates() {
        let names = json!({"test-package":"write","test-packagea":"write","test-packageb":"write"});
        assert_eq!(
            available("test-package", names, None),
            ["test-package", "test-packagea", "test-packageb"]
        );
        assert!(available("pkg", json!({}), None).is_empty());
        let names = json!({"test-package":"write","test-packagea":"write"});
        assert_eq!(
            available("", names, None),
            ["test-package", "test-packagea"]
        );
    }

    #[test]
    fn logged_out() {
        let names = complete_with(
            "test-package",
            || Err("E404".into()),
            |_| panic!("no account"),
            |_| panic!("no package"),
        )
        .unwrap();
        assert!(names.is_empty());
    }

    #[test]
    fn extra_arguments() {
        assert!(completion(1, "").unwrap().is_empty());
    }
}
