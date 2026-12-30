//! Ports of workspaces/config/test/{index,extension-file}.js.
use modpkg_config::{Config, Source};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

type Options = BTreeMap<String, String>;
fn options(pairs: &[(&str, &str)]) -> Options {
    pairs.iter().map(|&(k, v)| (k.into(), v.into())).collect()
}
fn env(root: &Path) -> Options {
    Options::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ])
}
fn load(root: &Path, cli: &[(&str, &str)]) -> Config {
    Config::load_from(root, &env(root), &options(cli), None).unwrap()
}
#[test]
fn extension_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = load(root, &[]);
    assert_eq!(config.get("extension-file"), None);
    assert_eq!(config.flat_at(0)["ignoreExtension"], false);
    fs::create_dir(root.join("home")).unwrap();
    fs::write(root.join("home/.npmrc"), "extension-file=user/ext.mjs").unwrap();
    assert_eq!(load(root, &[]).source("extension-file"), Some(Source::User));
    fs::write(
        root.join(".npmrc"),
        "extension-file=tools/ext.mjs\nignore-scripts=true",
    )
    .unwrap();
    let config = load(root, &[]);
    assert_eq!(config.source("extension-file"), Some(Source::Project));
    assert_eq!(
        Path::new(config.get("extension-file").unwrap()),
        root.join("tools/ext.mjs")
    );
    let flat = config.flat_at(0);
    assert_eq!(flat["ignoreExtension"], true);
    assert_eq!(flat["ignoreScripts"], true);
    fs::write(root.join(".npmrc"), "ignore-extension=true").unwrap();
    let config = load(root, &[("extension-file", "tools/ext.cjs")]);
    assert_eq!(config.source("extension-file"), Some(Source::Cli));
    assert_eq!(config.flat_at(0)["ignoreExtension"], true);
}

#[test]
fn reject_builtin_as_user() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let builtin = root.join("npmrc");
    fs::write(&builtin, "registry=https://example.invalid").unwrap();
    let input = options(&[("userconfig", builtin.to_str().unwrap())]);
    let error = Config::load_from(root, &env(root), &input, Some(&builtin)).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "double-loading config \"{}\" as \"user\", previously loaded as \"builtin\"",
            builtin.display()
        )
    );
}

#[test]
fn ignored_project_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "fund=false").unwrap();
    for option in [("global", "true"), ("location", "global")] {
        let config = load(root, &[option]);
        assert_eq!(
            config.source_label(Source::Project).as_deref(),
            Some("(global mode enabled, ignored)")
        );
        assert_eq!(config.source("fund"), None);
        assert_eq!(
            config.path(Source::Project),
            Some(root.join(".npmrc").as_path())
        );
    }
    let config = load(
        root,
        &[("userconfig", root.join(".npmrc").to_str().unwrap())],
    );
    assert_eq!(
        config.source_label(Source::Project).as_deref(),
        Some("(same as \"user\" config, ignored)")
    );
    assert_eq!(config.source("fund"), Some(Source::User));
}

#[test]
fn exclusive_flags() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut env = env(root);
    let conflict = options(&[("save-dev", "true"), ("save-prod", "true")]);
    for source in [Source::Cli, Source::Environment] {
        let mut cli = Options::new();
        if source == Source::Cli {
            cli = conflict.clone();
        } else {
            env.insert("npm_config_save_dev".into(), "true".into());
            env.insert("npm_config_save_prod".into(), "true".into());
        }
        let error = Config::load_from(root, &env, &cli, None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "--save-prod cannot be provided when using --save-dev"
        );
    }
    env.remove("npm_config_save_prod");
    let config = Config::load_from(root, &env, &options(&[("save-prod", "true")]), None).unwrap();
    assert_eq!(config.get("save-prod"), Some("true"));
    assert_eq!(config.source("save-dev"), None);
    assert_eq!(config.display_layers()[&Source::Default]["save-dev"], false);
    assert_eq!(config.flat_at(0)["saveType"], "prod");
}

#[test]
fn save_raw_interpolation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut env = env(root);
    env.insert("TEST".into(), "test value".into());
    let reload = || Config::load_from(root, &env, &Options::new(), None).unwrap();
    reload()
        .save(Source::User, &options(&[("tag", "${TEST}")]))
        .unwrap();
    assert_eq!(reload().get("tag"), Some("test value"));
    reload()
        .save(Source::User, &options(&[("scope", "${SOMETHING}")]))
        .unwrap();
    let raw = fs::read_to_string(root.join("home/.npmrc")).unwrap();
    assert!(raw.contains("tag=${TEST}"));
    assert!(!raw.contains("test value"));
}

#[test]
fn release_age_precedence() {
    const DAY: i64 = 86_400_000;
    const NOW: i64 = 1_700_000_000_000;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let earlier = "before=2020-01-01T00:00:00.000Z";
    let explicit = "2024-01-15T00:00:00.000Z";
    for (rc, age, cli, expected) in [
        (
            "",
            None,
            vec![("min-release-age", "30")],
            json!(NOW - 30 * DAY),
        ),
        (
            "min-release-age=7",
            None,
            vec![("before", explicit)],
            json!(explicit),
        ),
        (
            "min-release-age=30",
            None,
            vec![("min-release-age", "0")],
            json!(null),
        ),
        (
            "",
            None,
            vec![("min-release-age", "1"), ("before", explicit)],
            json!(explicit),
        ),
        ("", None, vec![("min-release-age", "0")], json!(null)),
        (
            earlier,
            None,
            vec![("min-release-age", "7")],
            json!(NOW - 7 * DAY),
        ),
        (earlier, None, vec![("min-release-age", "0")], json!(null)),
        ("", Some("7"), vec![], json!(NOW - 7 * DAY)),
        (earlier, Some("0"), vec![], json!(null)),
        (
            "",
            Some("30"),
            vec![("min-release-age", "3")],
            json!(NOW - 3 * DAY),
        ),
    ] {
        fs::write(root.join(".npmrc"), rc).unwrap();
        let mut env = env(root);
        if let Some(days) = age {
            env.insert("npm_config_min_release_age".into(), days.into());
        }
        let cli = options(&cli);
        let config = Config::load_from(root, &env, &cli, None).unwrap();
        assert_eq!(config.flat_at(NOW)["before"], expected);
        if let Some(raw) = cli.get("min-release-age") {
            assert_eq!(config.get("min-release-age"), Some(raw.as_str()));
        }
    }
}

#[test]
fn age_exclusions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (rc, cli, expected) in [
        ("", vec![], json!([])),
        (
            "",
            vec![("min-release-age-exclude", "@myorg/*")],
            json!(["@myorg/*"]),
        ),
        (
            "",
            vec![("min-release-age-exclude", "@myorg/*\n\nlodash")],
            json!(["@myorg/*", "lodash"]),
        ),
        (
            "min-release-age-exclude = @myorg/* , lodash ,@myorg/*",
            vec![],
            json!(["@myorg/*", "lodash"]),
        ),
    ] {
        fs::write(root.join(".npmrc"), rc).unwrap();
        let cfg = load(root, &cli);
        assert_eq!(json!(cfg.min_release_age_exclude()), expected);
        assert_eq!(cfg.flat_at(0)["minReleaseAgeExclude"], expected);
    }
}

#[test]
fn global_ignore() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = load(root, &[("prefix", "global")]);
    let file = root.join("global").join("etc").join("npmignore");
    assert_eq!(Path::new(config.get("global-ignore-file").unwrap()), file);
    assert_eq!(config.source("global-ignore-file"), Some(Source::Default));
    assert_eq!(config.flat_at(0)["globalIgnoreFile"], json!(file));
    let config = load(
        root,
        &[
            ("prefix", "global"),
            ("global-ignore-file", "custom/.npmignore"),
        ],
    );
    assert_eq!(
        Path::new(config.get("global-ignore-file").unwrap()),
        root.join("custom/.npmignore")
    );
    assert_eq!(config.source("global-ignore-file"), Some(Source::Cli));
}

#[test]
fn double_load_redacts_expanded_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut env = env(root);
    let builtin = root.join("private-fixture");
    env.insert("SECRET_PATH".into(), builtin.display().to_string());
    let input = options(&[("userconfig", "${SECRET_PATH}")]);
    let error = Config::load_from(root, &env, &input, Some(&builtin)).unwrap_err();
    assert!(!error.to_string().contains("private-fixture"));
    assert!(error.to_string().contains("(protected)"));
}

// npm/cli 7acc3775 workspaces/config/lib/index.js checks each key as
// declared, including explicitly false values and repeated INI keys.
#[test]
fn exclusive_file_flags_report_the_first_conflict_in_declaration_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let peer = "save-peer=true\nsave-peer=false\nsave-dev=true\nsave-prod=true\n";
    let optional = "save-optional=false\nsave-dev=true\nsave-peer=false\n";
    for (contents, first) in [(peer, "save-peer"), (optional, "save-optional")] {
        fs::write(root.join(".npmrc"), contents).unwrap();
        let err = Config::load_from(root, &env(root), &Options::new(), None).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("--save-dev cannot be provided when using --{first}")
        );
    }
}
