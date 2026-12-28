//! Report the destination selected after package lifecycle hooks.
//! Displaying a registry never authorizes an upload.
use modpkg_config::Config;
use serde_json::Value;

pub(super) fn selected<'a>(
    explicit: Option<&'a str>,
    manifest: Option<&'a str>,
    config: &'a Config,
    package: &str,
) -> &'a str {
    // An explicit upload destination is already bound by the command.
    // For implicit previews apply scoped npmrc settings before registry.
    explicit
        .or_else(|| {
            let scope = package
                .strip_prefix('@')
                .and_then(|p| p.split_once('/').map(|(scope, _)| scope))
                .or_else(|| config.get("scope").map(|s| s.trim_start_matches('@')))?;
            config.get(&format!("@{scope}:registry"))
        })
        .or(manifest)
        .unwrap_or_else(|| config.registry_for(package))
}

pub(super) fn summary(contents: &Value, stage: bool) -> String {
    let id = contents["id"].as_str().unwrap_or_default();
    match (stage, contents["stageId"].as_str()) {
        (true, Some(stage_id)) => format!("+ {id} (staged with id {stage_id})"),
        (true, None) => format!("+ {id} (staged)"),
        (false, _) => format!("+ {id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_libnpmpublish::{Options, publish};
    use serde_json::json;
    use std::{collections::BTreeMap, fs};

    const OTHER: &str = "https://other.registry.npmjs.org";
    const PACKAGE: &str = "@npmcli/test-package";

    // Exercise the real directory pack and script path with no upload
    // capability. The observer receives only the post-hook registry decision.
    fn inspect(stage: bool, prepare: bool, observe: impl FnOnce(&std::path::Path, &[String])) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir(&root).unwrap();
        let user = temp.path().join("user.npmrc");
        fs::write(
            &user,
            "//other.registry.npmjs.org/:_authToken=test-other-token\n",
        )
        .unwrap();
        let cli = BTreeMap::from([("userconfig".into(), user.display().to_string())]);
        let cfg = Config::load_from(&root, &Default::default(), &cli, None).unwrap();
        let mut manifest =
            json!({"name":PACKAGE,"version":"1.0.0","description":"npm test package"});
        if prepare {
            manifest["scripts"] = json!({"prepare":"cp new.json package.json"});
            let mut updated = manifest.clone();
            updated["publishConfig"] = json!({"registry":OTHER});
            fs::write(root.join("new.json"), updated.to_string()).unwrap();
        } else {
            manifest["publishConfig"] = json!({"registry":OTHER,"other":"not defined"});
            if !stage {
                manifest["scripts"] = json!({
                    "prepublishOnly":"touch scripts-prepublishonly",
                    "prepublish":"touch scripts-prepublish",
                    "publish":"touch scripts-publish",
                    "postpublish":"touch scripts-postpublish"
                });
            }
        }
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        let report = publish(
            &root,
            &Options {
                stage,
                ..Options::default()
            },
            std::slice::from_ref(&root),
            None,
        )
        .unwrap();
        assert_eq!(report.contents["name"], PACKAGE);
        let raw = selected(None, report.publish_registry.as_deref(), &cfg, PACKAGE);
        assert_eq!(raw, OTHER);
        let route = if stage {
            "-/stage/package/@npmcli%2ftest-package"
        } else {
            "@npmcli%2ftest-package"
        };
        let target = modpkg_npm_registry_fetch::endpoint(raw, route).unwrap();
        let auth = modpkg_npm_registry_fetch::get_auth(target.as_str(), &cfg)
            .unwrap()
            .unwrap();
        assert!(auth == "Bearer test-other-token");
        assert_eq!(
            summary(&report.contents, stage),
            if stage {
                "+ @npmcli/test-package@1.0.0 (staged)"
            } else {
                "+ @npmcli/test-package@1.0.0"
            }
        );
        observe(&root, &report.config_warnings);
    }

    // npm/cli test/lib/commands/publish.js:28
    #[test]
    #[cfg(unix)]
    fn manifest_registry_and_scripts() {
        inspect(false, false, |root, warnings| {
            for file in [
                "scripts-prepublishonly",
                "scripts-publish",
                "scripts-postpublish",
            ] {
                assert!(root.join(file).is_file());
            }
            assert!(!root.join("scripts-prepublish").exists());
            assert_eq!(
                warnings,
                [
                    "Unknown publishConfig config \"other\". This will stop working in the next major version of npm. See `npm help npmrc` for supported config options."
                ]
            );
        });
    }

    // npm/cli test/lib/commands/publish.js:63
    #[test]
    #[cfg(unix)]
    fn prepare_reloads_manifest_registry() {
        inspect(false, true, |_, warnings| assert!(warnings.is_empty()));
    }

    // npm/cli test/lib/commands/stage/index.js:243
    #[test]
    fn stage_manifest_registry() {
        inspect(true, false, |_, warnings| {
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains("Unknown publishConfig"));
        });
    }
}
