//! CI detection from ci-info 4.4.0 in npm 12.2.3. See ci_info.LICENSE.
use std::sync::OnceLock;

pub(crate) struct Ci {
    pub name: Option<&'static str>,
    pub active: bool,
}

pub(crate) fn current() -> &'static Ci {
    static INFO: OnceLock<Ci> = OnceLock::new();
    INFO.get_or_init(|| detect(|key| std::env::var(key).ok()))
}

fn detect(get: impl Fn(&str) -> Option<String>) -> Ci {
    if get("CI").as_deref() == Some("false") {
        return Ci {
            name: None,
            active: false,
        };
    }
    let present = |key: &str| get(key).is_some_and(|value| !value.is_empty());
    // ci-info iterates vendors.json in order. The last match supplies the name.
    let name = match () {
        () if present("XCS") => Some("Xcode Server"),
        () if present("CI_XCODE_PROJECT") => Some("Xcode Cloud"),
        () if get("CI").as_deref() == Some("woodpecker") => Some("Woodpecker"),
        () if present("APPCENTER_BUILD_ID") => Some("Visual Studio App Center"),
        () if present("NOW_BUILDER") || present("VERCEL") => Some("Vercel"),
        () if present("VELA") => Some("Vela"),
        () if present("TRAVIS") => Some("Travis CI"),
        () if present("TEAMCITY_VERSION") => Some("TeamCity"),
        () if present("TASK_ID") && present("RUN_ID") => Some("TaskCluster"),
        () if present("STRIDER") => Some("Strider CD"),
        () if get("CI_NAME").as_deref() == Some("sourcehut") => Some("Sourcehut"),
        () if present("SEMAPHORE") => Some("Semaphore"),
        () if present("SCREWDRIVER") => Some("Screwdriver"),
        () if present("SAILCI") => Some("Sail CI"),
        () if present("RENDER") => Some("Render"),
        () if present("RELEASE_BUILD_ID") => Some("ReleaseHub"),
        () if present("PROW_JOB_ID") => Some("Prow"),
        () if present("NEVERCODE") => Some("Nevercode"),
        () if present("NETLIFY") => Some("Netlify CI"),
        () if present("MAGNUM") => Some("Magnum CI"),
        () if present("LAYERCI") => Some("LayerCI"),
        () if present("JENKINS_URL") && present("BUILD_ID") => Some("Jenkins"),
        () if present("HUDSON_URL") => Some("Hudson"),
        () if get("NODE").is_some_and(|v| v.contains("/app/.heroku/node/bin/node")) => {
            Some("Heroku")
        }
        () if present("HARNESS_BUILD_ID") => Some("Harness CI"),
        () if present("BUILDER_OUTPUT") => Some("Google Cloud Build"),
        () if present("GO_PIPELINE_LABEL") => Some("GoCD"),
        () if present("GITLAB_CI") => Some("GitLab CI"),
        () if present("GITHUB_ACTIONS") => Some("GitHub Actions"),
        () if present("GITEA_ACTIONS") => Some("Gitea Actions"),
        () if present("GERRIT_PROJECT") => Some("Gerrit"),
        () if present("EAS_BUILD") => Some("Expo Application Services"),
        () if present("EARTHLY_CI") => Some("Earthly"),
        () if present("DSARI") => Some("dsari"),
        () if present("DRONE") => Some("Drone"),
        () if get("CI_NAME").as_deref() == Some("codeship") => Some("Codeship"),
        () if present("CM_BUILD_ID") => Some("Codemagic"),
        () if present("CF_BUILD_ID") => Some("Codefresh"),
        () if present("WORKERS_CI") => Some("Cloudflare Workers"),
        () if present("CF_PAGES") => Some("Cloudflare Pages"),
        () if present("CIRRUS_CI") => Some("Cirrus CI"),
        () if present("CIRCLECI") => Some("CircleCI"),
        () if present("BUILDKITE") => Some("Buildkite"),
        () if present("BUDDY_WORKSPACE_ID") => Some("Buddy"),
        () if present("BITRISE_IO") => Some("Bitrise"),
        () if present("BITBUCKET_COMMIT") => Some("Bitbucket Pipelines"),
        () if present("bamboo_planKey") => Some("Bamboo"),
        () if present("TF_BUILD") => Some("Azure Pipelines"),
        () if present("CODEBUILD_BUILD_ARN") => Some("AWS CodeBuild"),
        () if present("APPVEYOR") => Some("AppVeyor"),
        () if present("AC_APPCIRCLE") => Some("Appcircle"),
        () if present("ALPIC_HOST") => Some("Alpic"),
        () if present("AGOLA_GIT_REF") => Some("Agola CI"),
        () => None,
    };
    let active = name.is_some()
        || [
            "BUILD_ID",
            "BUILD_NUMBER",
            "CI",
            "CI_APP_ID",
            "CI_BUILD_ID",
            "CI_BUILD_NUMBER",
            "CI_NAME",
            "CONTINUOUS_INTEGRATION",
            "RUN_ID",
        ]
        .into_iter()
        .any(present);
    Ci { name, active }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn from(values: &[(&str, &str)]) -> Ci {
        detect(|key| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn vendor_conditions_preserve_precedence_and_disable_switch() {
        assert!(!from(&[("CI", "false"), ("GITHUB_ACTIONS", "true")]).active);
        assert!(!from(&[("JENKINS_URL", "url")]).active);
        assert!(from(&[("BUILD_ID", "1")]).active);
        assert_eq!(
            from(&[("BUILD_ID", "1"), ("JENKINS_URL", "url")]).name,
            Some("Jenkins")
        );
        assert_eq!(from(&[("CI_NAME", "sourcehut")]).name, Some("Sourcehut"));
        assert_eq!(
            from(&[("NODE", "/app/.heroku/node/bin/node")]).name,
            Some("Heroku")
        );
        assert_eq!(from(&[("NOW_BUILDER", "1")]).name, Some("Vercel"));
        assert_eq!(
            from(&[("GITHUB_ACTIONS", "1"), ("GITLAB_CI", "1")]).name,
            Some("GitLab CI")
        );
    }

    // The bundled table can gain vendors independently of the CLI command list.
    // Exercise its original detector with one clean environment per provider.
    #[test]
    fn bundled_ci_info_reports_the_same_provider_for_every_vendor() {
        let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") else {
            return;
        };
        let output=std::process::Command::new("node")
        .args(["-e",r#"
const { createRequire } = require('node:module')
const req = createRequire(require('node:path').resolve(process.argv[1]))
const file = req.resolve('ci-info')
const vendors = require(require('node:path').join(require('node:path').dirname(file),'vendors.json'))
function env(rule) {
  if (typeof rule === 'string') return { [rule]: '1' }
  if (Array.isArray(rule)) return Object.assign({}, ...rule.map(env))
  if (rule.any) return env(rule.any[0])
  if (rule.includes) return { [rule.env]: rule.includes }
  return rule
}
const rows = vendors.map(v => {
  process.env = env(v.env)
  delete require.cache[file]
  const info = require(file)
  return [process.env, info.name, info.isCI]
})
console.log(JSON.stringify(rows))
"#]).arg(oracle).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        type Row = (std::collections::BTreeMap<String, String>, String, bool);
        let rows: Vec<Row> = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(rows.len(), 53);
        for (env, name, active) in rows {
            let ci = detect(|key| env.get(key).cloned());
            assert_eq!(ci.name, Some(name.as_str()), "{env:?}");
            assert_eq!(ci.active, active, "{env:?}");
        }
    }
}
