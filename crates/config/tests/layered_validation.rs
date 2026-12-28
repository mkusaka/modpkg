//! Layered loading cases from @npmcli/config test/index.js:316,581.
//! Use immutable Source values in place of JavaScript ConfigData setters.
use modpkg_config::{
    ConfigLoader, Executables, Source,
    definition::{Definition, reference},
    validation::Report,
};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

fn load(full: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let project = base.join(if full { "project" } else { "project-no-config" });
    let home = base.join("user");
    let prefix = base.join("global");
    let builtin = base.join("npm/npmrc");
    let global = prefix.join("etc").join("npmrc");
    let custom = home.join(".npmrc-from-builtin");
    let user = home.join(".npmrc");
    let project_rc = project.join(".npmrc");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(prefix.join("etc")).unwrap();
    fs::create_dir_all(base.join("npm")).unwrap();
    fs::write(
        &builtin,
        "builtin-config=true\nall=true\nfoo=from-builtin\nuserconfig=~/.npmrc-from-builtin",
    )
    .unwrap();
    fs::write(
        &global,
        "global-config=true\nfoo=from-global\nuserconfig=~/should-not-load-this-file",
    )
    .unwrap();
    fs::write(
        &user,
        format!(
            "default-user-config-in-home=true\nfoo=from-default-userconfig\nprefix={}",
            prefix.display()
        ),
    )
    .unwrap();
    fs::write(
        &custom,
        format!(
            "user-config-from-builtin=true\njson=true\ndefault-user-config-in-home=true\n\
             foo=from-custom-userconfig\nglobalconfig={}",
            prefix.join("etc/npmrc").display()
        ),
    )
    .unwrap();
    if full {
        fs::create_dir(project.join("node_modules")).unwrap();
        fs::write(
            &project_rc,
            "project-config=true\nfoo=from-project-config\nloglevel=yolo",
        )
        .unwrap();
    } else {
        fs::write(project.join("package.json"), r#"{"name":"@scope/project"}"#).unwrap();
    }

    let mut loader = ConfigLoader::from_process().unwrap();
    loader.cwd = project.clone();
    loader.env = BTreeMap::from([
        ("HOME".into(), home.display().to_string()),
        ("PREFIX".into(), prefix.display().to_string()),
        ("npm_config_foo".into(), "from-env".into()),
        ("npm_config_global".into(), String::new()),
    ]);
    let env_prefix = base.join("something");
    if full {
        loader
            .env
            .insert("npm_config_prefix".into(), env_prefix.display().to_string());
    }
    let mut definitions: Vec<_> = reference().unwrap().into_iter().map(|(d, _)| d).collect();
    definitions.push(
        Definition::new(
            Some("multiple-numbers"),
            json!({"default":[],"type":["Array","Number"],"description":"one or more numbers"}),
        )
        .unwrap(),
    );
    let args = [
        ("version", json!(true)),
        ("audit", json!(false)),
        ("also", json!("dev")),
        ("registry", json!("hello")),
        ("proxy", json!("hello")),
        ("omit", json!("cucumber")),
        ("access", json!("blueberry")),
        (
            "multiple-numbers",
            json!("what kind of fruit is not a number"),
        ),
        ("multiple-numbers", json!("a baNaNa!!")),
        ("prefix", json!(true)),
    ];
    let mut report = Report::default();
    report.check(Source::Cli, args.iter().map(|(k, v)| (*k, v)), &definitions);
    assert!(!report.valid());
    // Only supply the valid CLI arguments to the loader. Invalid raw options
    // must not be turned into paths or used for requests.
    let mut cli = BTreeMap::new();
    for (position, (key, value)) in args.iter().enumerate() {
        if report
            .issues()
            .iter()
            .any(|issue| issue.position == position && !issue.deprecated)
        {
            continue;
        }
        let value = value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string());
        cli.insert((*key).to_owned(), value);
    }
    assert_eq!(cli.len(), 3);
    let path = full.then_some(builtin.as_path());
    assert!(!loader.loaded());
    assert_eq!(loader.global_prefix(), None);
    loader.load(&cli, path).unwrap();
    assert!(loader.loaded());
    let expected_prefix = if full { &env_prefix } else { &prefix };
    assert_eq!(loader.global_prefix(), Some(expected_prefix.as_path()));
    let cfg = loader.config().unwrap();
    report.check_files(cfg, &definitions);
    let mut expected = vec![
        ("registry", "Must be full url with \"http://\""),
        ("proxy", "Must be full url with \"http://\""),
        ("omit", "Must be one or more of: dev, optional, peer"),
        (
            "access",
            "Must be one of: null, restricted, public, private",
        ),
        ("multiple-numbers", "Must be one or more numeric value"),
        ("multiple-numbers", "Must be one or more numeric value"),
        ("prefix", "Must be valid filesystem path"),
        ("also", "Please use --include=dev instead."),
    ];
    if full {
        expected.push((
            "loglevel",
            "Must be one of: silent, error, warn, notice, http, info, verbose, silly",
        ));
    }
    assert_eq!(report.issues().len(), expected.len());
    for (issue, (key, reason)) in report.issues().iter().zip(expected) {
        let source = if key == "loglevel" {
            Source::Project
        } else {
            Source::Cli
        };
        assert_eq!(issue.source, source);
        assert_eq!(issue.key, key);
        assert_eq!(issue.reason, reason);
        assert_eq!(issue.deprecated, key == "also");
    }

    let user_path = if full { &custom } else { &user };
    let mut sources = BTreeMap::from([
        (Source::Default, "default values".into()),
        (Source::Cli, "command line options".into()),
        (Source::Environment, "environment".into()),
        (Source::Global, global.display().to_string()),
        (Source::User, user_path.display().to_string()),
    ]);
    if full {
        sources.insert(Source::Builtin, builtin.display().to_string());
        sources.insert(Source::Project, project_rc.display().to_string());
    }
    assert_eq!(cfg.loaded_sources(), sources);
    assert_eq!(cfg.get("version"), Some("true"));
    assert_eq!(cfg.get("audit"), Some("false"));
    assert_eq!(cfg.get("foo"), Some("from-env"));
    assert_eq!(cfg.get("global-config"), Some("true"));
    assert_eq!(cfg.get("default-user-config-in-home"), Some("true"));
    for key in [
        "user-config-from-builtin",
        "project-config",
        "builtin-config",
    ] {
        assert_eq!(cfg.get(key), full.then_some("true"));
    }
    assert!(cfg.get_all_at(Source::Environment, "global").is_empty());
    assert_eq!(cfg.display_layers()[&Source::Default]["global"], false);
    assert!(cfg.is_default("global"));
    assert_eq!(cfg.prefix(), Some(project.as_path()));
    assert_eq!(cfg.find("no config value here").unwrap(), None);
    if !full {
        return;
    }
    assert_eq!(cfg.get("prefix").map(Path::new), Some(env_prefix.as_path()));
    let mut env = loader.env.clone();
    cfg.set_envs(
        &mut env,
        &project,
        Executables {
            npm: "mod",
            node: "node",
            node_gyp: "node-gyp",
        },
    );
    assert_eq!(env["npm_config_audit"], "");
    assert_eq!(env["npm_config_foo"], "from-env");
    // Native exports are intentionally restricted to known child options.
    assert_eq!(env["npm_config_all"], "true");
    assert_eq!(env["npm_config_json"], "true");
    assert!(!env.contains_key("npm_config_builtin_config"));
    for key in [
        "version",
        "foo",
        "project-config",
        "user-config-from-builtin",
        "global-config",
        "builtin-config",
    ] {
        assert!(!cfg.is_default(key));
    }
    // npm's fixture saves foo. The native editor only writes recognized keys.
    let changes = BTreeMap::from([("tag".into(), "quux".into())]);
    loader.save(Source::Global, &changes).unwrap();
    let saved = fs::read_to_string(global).unwrap();
    assert!(saved.contains("tag=quux"));
    assert!(saved.contains("foo=from-global"));
    loader.set("global", "true").unwrap();
    assert_eq!(
        loader.config().unwrap().prefix(),
        Some(env_prefix.as_path())
    );
    loader.set("global", "false").unwrap();
    assert_eq!(loader.find("global").unwrap(), Some(Source::Cli));
    loader.delete("global").unwrap();
    assert!(loader.config().unwrap().is_default("global"));
    assert!(loader.config().unwrap().is_default("registry"));
    loader.set("registry", "https://example.invalid/").unwrap();
    assert!(!loader.config().unwrap().is_default("registry"));
    loader.delete("registry").unwrap();
    assert!(loader.config().unwrap().is_default("registry"));
    assert_eq!(
        loader.load(&cli, path).unwrap_err().to_string(),
        "attempting to load npm config multiple times"
    );
}

#[test]
fn all_layers() {
    load(true);
}

#[test]
fn no_builtin_or_project() {
    load(false);
}

#[test]
fn valid_lists_and_redacted_invalid_options() {
    let definitions: Vec<_> = reference().unwrap().into_iter().map(|(d, _)| d).collect();
    let mut report = Report::default();
    let valid = [
        ("omit", json!(["dev", "optional"])),
        ("proxy", json!(false)),
        ("registry", json!("https://registry.example/")),
        ("access", json!("public")),
        ("also", json!("dev")),
        ("fetch-retries", json!(2)),
    ];
    report.check(
        Source::Cli,
        valid.iter().map(|(k, v)| (*k, v)),
        &definitions,
    );
    assert!(report.valid());
    assert_eq!(report.issues().len(), 1);
    assert!(report.issues()[0].deprecated);
    let invalid = json!("not-a-url-with-private-data");
    report.check(Source::Cli, [("proxy", &invalid)], &definitions);
    assert!(!report.valid());
    assert!(!format!("{:?}", report.issues()).contains("private-data"));
}
