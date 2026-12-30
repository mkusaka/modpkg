//! CI detection from ci-info 4.4.0 in npm 12.2.3. See ci_info.LICENSE.

pub struct Ci {
    pub name: Option<&'static str>,
    pub active: bool,
}

/// Run ci-info against a supplied environment without consulting the host.
pub fn detect(get: impl Fn(&str) -> Option<String>) -> Ci {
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
