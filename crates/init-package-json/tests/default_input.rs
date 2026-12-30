//! npm/init-package-json v9.0.0. Inject answers in place of the TAP
//! subprocess prompts and keep each project, configuration and home isolated.
use modpkg_config::Config;
use modpkg_init_package_json::prepare;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture {
    home: PathBuf,
    root: PathBuf,
}
impl Fixture {
    fn new(name: &str) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let home = std::env::temp_dir().join(format!(
            "mod-init-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        let root = home.join(name);
        fs::create_dir(&root).unwrap();
        Self { home, root }
    }
    fn config(&self, env: &[(&str, &str)], cli: &[(&str, &str)]) -> Config {
        let mut variables = BTreeMap::from([
            ("PREFIX".into(), self.home.display().to_string()),
            ("HOME".into(), self.home.display().to_string()),
        ]);
        variables.extend(env.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())));
        let flags = cli
            .iter()
            .map(|&(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        Config::load_from(&self.root, &variables, &flags, None).unwrap()
    }
    fn file(&self, path: &str, content: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    fn existing(&self, value: Value) {
        self.file("package.json", &value.to_string())
    }
    fn yes(&self, settings: &[(&str, &str)]) -> Value {
        prepare(&self.root, &self.config(&[], settings), false, |_, _| {
            panic!("unexpected prompt")
        })
        .unwrap()
        .content
    }
    fn interactive(&self, settings: &[(&str, &str)], answers: &[(&str, &str)]) -> Value {
        let mut inputs = answers.iter().copied().peekable();
        let result = prepare(&self.root, &self.config(&[], settings), true, |label, _| {
            if let Some((_, value)) = inputs.next_if(|(name, _)| *name == label) {
                return Ok(value.to_owned());
            }
            Ok(String::new())
        })
        .unwrap();
        assert!(inputs.next().is_none());
        result.content
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn defaults(name: &str) -> Value {
    json!({"name":name,"version":"1.0.0","description":"","main":"index.js","keywords":[],"scripts":{"test":"echo \"Error: no test specified\" && exit 1"},"type":"commonjs"})
}

fn interactive_defaults(name: &str) -> Value {
    let mut pkg = defaults(name);
    pkg.as_object_mut().unwrap().shift_remove("keywords");
    pkg
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js
// and init-package-json.js: a nullish prompt answer skips assignment.
#[test]
fn blank_keywords_differ_from_noninteractive_defaults() {
    let f = Fixture::new("demo");
    assert!(f.interactive(&[], &[]).get("keywords").is_none());
    assert_eq!(f.yes(&[])["keywords"], json!([]));
    for value in [Value::Null, json!(false), json!(0)] {
        f.existing(json!({"keywords":value}));
        let pkg = f.interactive(&[], &[]);
        assert_eq!(pkg.get("keywords"), Some(&value));
        assert_eq!(f.yes(&[])["keywords"], json!([]));
    }
    f.existing(json!({"keywords":""}));
    assert_eq!(f.interactive(&[], &[])["keywords"], json!([]));
}

#[test]
fn yes_defaults() {
    let name = "tap-testdir-yes-defaults---yes-defaults";
    assert_eq!(Fixture::new(name).yes(&[]), defaults(name));
}

#[test]
fn scope() {
    let name = "tap-testdir-scope-in-config---yes-with-scope";
    let f = Fixture::new(name);
    assert_eq!(
        f.yes(&[("scope", "@scoped")]),
        defaults(&format!("@scoped/{name}"))
    );
    f.existing(json!({"name":"@already/scoped","version":"1.0.0"}));
    assert_eq!(f.yes(&[("scope", "@still")])["name"], "@still/scoped");
}

#[test]
fn default_package_names() {
    for (dir, expected) in [
        ("name with spaces", "name-with-spaces"),
        ("node-package.js", "package"),
        ("node-  Demo  .js", "-demo-"),
        ("Foo\u{feff}Bar.js", "foo-bar"),
        (
            "capital letters and  multiple   spaces",
            "capital-letters-and-multiple-spaces",
        ),
    ] {
        assert_eq!(Fixture::new(dir).yes(&[])["name"], expected);
    }
}

// npm/init-package-json v9.0.0 lib/default-input.js getName and keywords.
// A leading hyphen requires a new answer when accepting the suggestion.
#[test]
fn retry_suggested_name_and_split_keywords_with_javascript_whitespace() {
    let f = Fixture::new("node-   Foo  -js");
    let answers = [
        ("package name", ""),
        ("package name", "new-name"),
        ("keywords", "a\u{feff}b,c\u{85}d"),
    ];
    let pkg = f.interactive(&[], &answers);
    assert_eq!(pkg["name"], "new-name");
    assert_eq!(pkg["keywords"], json!(["a", "b", "c\u{85}d"]));
}

#[test]
fn retry_invalid_names() {
    let f = Fixture::new("test-project");
    for (invalid, name) in [
        ("the name", "the-name"),
        ("the name should be this", "the-name-should-be-this"),
        ("THE-NAME", "the-name"),
    ] {
        assert_eq!(
            f.interactive(&[], &[("package name", invalid), ("package name", name)]),
            interactive_defaults(name)
        );
    }
}

#[test]
fn bin_after_name_prompt() {
    let f = Fixture::new("test-project");
    f.file("bin/run.js", "");
    assert_eq!(
        f.interactive(&[], &[("package name", "auto-bin-test")])["bin"],
        json!({"auto-bin-test":"bin/run.js"})
    );
}

// npm/init-package-json v9.0.0 lib/default-input.js uses directory entries
// for both suggestions, irrespective of file type or directory order.
#[test]
fn bin_and_test_script_suggestions_match_readdir_names() {
    let f = Fixture::new("demo");
    f.file("bin/beta.js", "");
    fs::create_dir(f.root.join("bin/alpha.js")).unwrap();
    assert_eq!(f.yes(&[])["bin"], json!({"demo":"bin/alpha.js"}));

    for (entry, command) in [
        ("tap", "tap test/*.js"),
        ("expresso", "expresso test"),
        ("mocha", "mocha"),
    ] {
        f.file(&format!("node_modules/{entry}"), "");
        assert_eq!(f.yes(&[])["scripts"]["test"], command);
    }
    let settings = f.config(&[], &[]);
    let pkg = prepare(&f.root, &settings, true, |label, current| {
        if label == "test command" {
            assert_eq!(current, "mocha");
            return Ok("custom".into());
        }
        Ok(String::new())
    })
    .unwrap();
    assert_eq!(pkg.content["scripts"]["test"], "custom");
    f.existing(json!({"scripts":{"test":"existing"}}));
    assert_eq!(f.yes(&[])["scripts"]["test"], "existing");
}

#[test]
fn dependencies() {
    let name = "tap-testdir-dependencies-existing-dependencies";
    let f = Fixture::new(name);
    let flags = [("save-prefix", "^")];
    f.existing(
        json!({"dependencies":{"abbrev":"*","tap":"*"},"optionalDependencies":{"abbrev":"*"}}),
    );
    let mut expected = defaults(name);
    expected["dependencies"] = json!({"tap":"*"});
    expected["optionalDependencies"] = json!({"abbrev":"*"});
    assert_eq!(f.yes(&flags), expected);
    f.existing(json!({"dependencies":{}}));
    assert!(f.yes(&flags).get("dependencies").is_none());
}

#[test]
fn author() {
    let f = Fixture::new("test-project");
    let settings = [
        ("init-author-name", "npmbot"),
        ("init-author-email", "npmbot@npmjs.com"),
        ("init-author-url", "https://npmjs.com"),
    ];
    let expected = "npmbot <npmbot@npmjs.com> (https://npmjs.com)";
    let mut seen = false;
    let pkg = prepare(
        &f.root,
        &f.config(&[], &settings),
        true,
        |label, current| {
            if label == "author" {
                seen = true;
                assert_eq!(current, expected);
            }
            Ok(String::new())
        },
    )
    .unwrap();
    assert!(seen);
    assert_eq!(pkg.content["author"], expected);
    assert_eq!(f.yes(&settings)["author"], expected);
    assert_eq!(f.yes(&settings[..1])["author"], "npmbot");
    assert!(
        f.interactive(&[], &[("package name", "the-name"), ("author", "")])
            .get("author")
            .is_none()
    );
    let author = "Existing Author <exist@npmjs.com>";
    f.existing(json!({"name":"existing-package","author":author}));
    assert_eq!(f.yes(&settings)["author"], author);
}

#[test]
fn license() {
    let f = Fixture::new("test-project");
    let mut expected = interactive_defaults("the-name");
    expected["license"] = "Apache-2.0".into();
    assert_eq!(
        f.interactive(
            &[],
            &[
                ("package name", "the-name"),
                ("license", "Apache"),
                ("license", "Apache-2.0")
            ]
        ),
        expected
    );
    assert!(
        f.interactive(&[], &[("package name", "the-name"), ("license", "")])
            .get("license")
            .is_none()
    );
    assert_eq!(f.yes(&[("init-license", "MIT")])["license"], "MIT");
    f.existing(json!({"name":"existing-package","license":"BSD-3-Clause"}));
    assert_eq!(f.yes(&[("init-license", "MIT")])["license"], "BSD-3-Clause");
}

// npm/package-json v8.0.0 test/normalize-data.js:342,350 and
// npm/init-package-json v9.0.0 test/license.js:8, including retry order.
#[test]
fn license_prompt_accepts_file_references_and_rejects_custom_spdx_ids() {
    let f = Fixture::new("test-project");
    for license in [
        "SEE LICENSE IN LICENSE.TXT",
        "SEE LICENCE IN NOTICE",
        "UNLICENCED",
        "MIT or ISC",
    ] {
        let answers = [
            ("license", "MIT OR LicenseRef-Private"),
            ("license", "SEE LICENSE IN "),
            ("license", license),
        ];
        assert_eq!(f.interactive(&[], &answers)["license"], license);
    }
}

#[test]
fn private_defaults() {
    let f = Fixture::new("test-project");
    for value in [true, false] {
        assert_eq!(
            f.yes(&[("init-private", &value.to_string())])["private"],
            value
        );
    }
    assert!(f.yes(&[]).get("private").is_none());
    f.existing(json!({"name":"existing","private":true}));
    assert_eq!(f.yes(&[])["private"], true);
    assert_eq!(f.yes(&[("init-private", "false")])["private"], true);
    f.existing(json!({"name":"existing"}));
    assert_eq!(f.yes(&[("init-private", "true")])["private"], true);
}

// npm/init-package-json v9.0.0 calls normalizeData from npm/package-json.
#[test]
fn init_normalizes_the_first_legacy_repository() {
    let f = Fixture::new("existing");
    let repositories = json!([
        "https://example.org/first.git",
        "https://example.org/second.git"
    ]);
    f.existing(json!({"repositories":repositories}));
    let manifest = f.yes(&[]);
    assert_eq!(manifest["repositories"], repositories);
    let fields = manifest.as_object().unwrap();
    let keys: Vec<_> = fields.keys().map(String::as_str).collect();
    let index = keys.iter().position(|k| *k == "repository").unwrap();
    assert_eq!(keys[index - 1], "scripts");
    assert_eq!(keys[index + 1], "keywords");
    assert_eq!(
        manifest["repository"],
        json!({"type":"git","url":"https://example.org/first.git"})
    );
}

#[test]
fn repository() {
    let f = Fixture::new("test-project");
    let repository = json!({"type":"git","url":"git+https://github.com/npm/cli.git"});
    let mut expected = interactive_defaults("the-name");
    expected["repository"] = repository.clone();
    expected["bugs"] = json!({"url":"https://github.com/npm/cli/issues"});
    expected["homepage"] = "https://github.com/npm/cli#readme".into();
    assert_eq!(
        f.interactive(
            &[],
            &[("package name", "the-name"), ("git repository", "npm/cli")]
        ),
        expected
    );
    for url in [
        "https://github.com/npm/cli.git",
        "git@github.com:npm/cli.git",
    ] {
        f.file(
            ".git/config",
            &format!("\n[remote \"origin\"]\n  url = {url}"),
        );
        let manifest = f.yes(&[]);
        assert_eq!(manifest["repository"], repository);
        assert_eq!(manifest["bugs"], expected["bugs"]);
        assert_eq!(manifest["homepage"], expected["homepage"]);
    }
    f.file(
        ".git/config",
        "[remote \"origin\"]\nurl = https://fixture:secret@example.invalid/x.git",
    );
    assert!(f.yes(&[]).get("repository").is_none());
}

#[test]
fn npm_config_defaults() {
    for source in ["env", "dotted", "dashed"] {
        let f = Fixture::new("test");
        f.existing(json!({"name":"test","main":"basic.js","directories":{"lib":"lib"}}));
        let fields = [
            ("init-author-name", "npmbot"),
            ("init-author-email", "n@p.m"),
            ("init-author-url", "http://npm.im"),
            ("init-license", "WTFPL"),
            ("init-version", "3.1.4"),
        ];
        let mut env = vec![];
        if source == "env" {
            env = vec![
                ("npm_config_yes", "yes"),
                ("npm_config_silent", "true"),
                ("npm_config_init_author_name", "npmbot"),
                ("npm_config_init_author_email", "n@p.m"),
                ("npm_config_init_author_url", "http://npm.im"),
                ("npm_config_init_license", "WTFPL"),
                ("npm_config_init_version", "3.1.4"),
            ];
        } else {
            let mut rc = "yes=true\nsilent=true\n".to_owned();
            for (key, value) in fields {
                let key = if source == "dotted" {
                    key.replace('-', ".")
                } else {
                    key.to_owned()
                };
                rc.push_str(&format!("{key}={value}\n"));
            }
            f.file(".npmrc", &rc);
        }
        let result = prepare(&f.root, &f.config(&env, &[]), false, |_, _| {
            panic!("unexpected prompt")
        })
        .unwrap();
        let mut expected = defaults("test");
        expected["version"] = "3.1.4".into();
        expected["directories"] = json!({"lib":"lib"});
        expected["main"] = "basic.js".into();
        expected["license"] = "WTFPL".into();
        expected["author"] = "npmbot <n@p.m> (http://npm.im/)".into();
        assert_eq!(result.content, expected, "{source}");
    }
}

// Native equivalent of test/fixtures/basic.fixture.js. The input provider
// receives only explicitly supplied configuration, never a user's npmrc.
fn basic_input(config: Value, name: &str, answer: &str) -> Option<Value> {
    let fixture = Fixture::new("test");
    let mut prompts = vec![];
    let mut ask = |label: &str, default: &str| -> Result<String, String> {
        prompts.push((label.to_string(), default.to_string()));
        Ok(match label {
            "name" => name,
            "description" => "description",
            "Is this OK?" => answer,
            _ => panic!("unexpected prompt"),
        }
        .to_owned())
    };
    let pkg=modpkg_init_package_json::prepare_with_input(&fixture.root,|basename,old|{
        assert_eq!(old,&json!({}));
        Ok(json!({"name":ask("name",basename)?,"version":"1.2.5","description":ask("description","")?,
            "author":"npmbot <n@p.m> (http://npm.im)","scripts":{"test":"make test"},"main":"main.js",
            "config":config,"package":old}))
    }).unwrap();
    let mut output = Vec::new();
    let result = modpkg_init_package_json::finish(pkg, false, false, ask, &mut output).unwrap();
    assert_eq!(
        json!(prompts),
        json!([
            ["name", "test"],
            ["description", ""],
            ["Is this OK?", "yes"]
        ])
    );
    let file = fixture.root.join("package.json");
    let output = String::from_utf8(output).unwrap();
    assert!(output.starts_with("About to write to "));
    if answer == "no" {
        assert!(output.contains("Aborted."));
        assert_eq!(
            fs::metadata(file).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    } else {
        let expected = json!({"name":name,"version":"1.2.5","description":"description","author":"npmbot <n@p.m> (http://npm.im)","scripts":{"test":"make test"},"main":"main.js","config":config,"package":{}});
        assert_eq!(result.as_ref(), Some(&expected));
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap(),
            expected
        );
    }
    result
}
#[test]
fn basic_prompts() {
    assert!(basic_input(json!({"foo":"bar"}), "the-name", "yes").is_some());
    assert!(basic_input(json!({}), "the-name", "yes").is_some());
    assert!(basic_input(json!({"foo":"bar"}), "the-name", "no").is_none());
}
#[test]
fn scoped_prompts() {
    assert!(basic_input(json!({"scope":"@foo"}), "@foo/test", "yes").is_some());
}
#[test]
fn silent_save() {
    let fixture = Fixture::new("test");
    let pkg = prepare(&fixture.root, &fixture.config(&[], &[]), false, |_, _| {
        panic!("unexpected prompt")
    })
    .unwrap();
    let mut output = Vec::new();
    let data = modpkg_init_package_json::finish(
        pkg,
        true,
        true,
        |_, _| panic!("unexpected prompt"),
        &mut output,
    )
    .unwrap();
    assert!(output.is_empty());
    assert!(data.is_some());
    assert!(fixture.root.join("package.json").is_file());
}

#[test]
fn normalize_people_and_keywords_before_stringifying_only_the_author() {
    let f = Fixture::new("metadata");
    f.existing(json!({
        "keywords": "alpha,beta, gamma,  delta",
        "author": "  A. Writer (https://example.org) <writer@example.org>",
        "contributors": ["Coder <coder@example.org>"],
        "maintainers": [{"name":"Maintainer","web":"https://example.org"}]
    }));
    let result = f.yes(&[]);
    assert_eq!(result["keywords"], json!(["alpha,beta", "gamma", "delta"]));
    assert_eq!(
        result["author"],
        "A. Writer <writer@example.org> (https://example.org)"
    );
    assert_eq!(
        result["contributors"],
        json!([{"name":"Coder","email":"coder@example.org"}])
    );
    assert_eq!(
        result["maintainers"],
        json!([{"name":"Maintainer","url":"https://example.org"}])
    );
    f.existing(json!({"keywords":["one", false, "", "two"]}));
    assert_eq!(f.yes(&[])["keywords"], json!(["one", "two"]));
}

#[test]
fn existing_project_links_override_hosted_repository_defaults() {
    let f = Fixture::new("existing");
    f.existing(json!({
        "repository": {"url":"https://github.com/npm/cli.git","directory":"workspaces/cli"},
        "bugs": "https://example.org/tickets",
        "homepage": "https://example.org/docs"
    }));
    let manifest = f.yes(&[]);
    assert_eq!(manifest["repository"]["directory"], "workspaces/cli");
    assert_eq!(
        manifest["bugs"],
        json!({"url":"https://example.org/tickets"})
    );
    assert_eq!(manifest["homepage"], "https://example.org/docs");
}

#[test]
fn init_normalizes_existing_scripts_bin_and_funding_before_saving() {
    let f = Fixture::new("app");
    f.existing(json!({
        "name":"@scope/app", "_from":"stale", "overrides":{},
        "scripts":{"test":"./node_modules/.bin/tester --mode ci","invalid":42},
        "bin":"./bin/cli.js", "funding":"https://example.org/sponsor"
    }));
    let result = f.yes(&[]);
    assert!(result.get("_from").is_none());
    assert!(result.get("overrides").is_none());
    assert_eq!(result["scripts"], json!({"test":"tester --mode ci"}));
    assert_eq!(result["bin"], json!({"app":"bin/cli.js"}));
    assert_eq!(result["funding"]["url"], "https://example.org/sponsor");
}

#[test]
fn native_template_preserves_explicit_multiple_bin_names() {
    let f = Fixture::new("app");
    let pkg = modpkg_init_package_json::prepare_with_input(&f.root, |_, _| {
        Ok(json!({
            "name":"demo", "version":"1.0.0",
            "bin":{"server":"./bin/start.js","client":"./bin/cli.js"}
        }))
    })
    .unwrap();
    assert_eq!(
        pkg.content["bin"],
        json!({"server":"bin/start.js","client":"bin/cli.js"})
    );
}

#[test]
fn native_project_defaults_respect_explicit_script_and_gypfile_settings() {
    let f = Fixture::new("native");
    f.file(".hidden.gyp", "{}");
    assert!(f.yes(&[]).get("gypfile").is_none());
    f.file("addon.gyp", "{}");
    let result = f.yes(&[]);
    assert_eq!(result["gypfile"], true);
    assert_eq!(result["scripts"]["install"], "node-gyp rebuild");

    f.existing(json!({"gypfile":false}));
    let opted_out = f.yes(&[]);
    assert_eq!(opted_out["gypfile"], false);
    assert!(opted_out["scripts"].get("install").is_none());

    for key in ["preinstall", "install"] {
        let scripts = json!({(key):"custom-build"});
        f.existing(json!({"scripts":scripts}));
        let explicit = f.yes(&[]);
        assert_eq!(explicit["scripts"], scripts);
        assert!(explicit.get("gypfile").is_none());
    }
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/default-input.js
// exports.repository checks only the two lines after the first origin.
#[test]
fn repository_uses_the_pinned_origin_lookahead() {
    let f = Fixture::new("test");
    let url = "https://example.org/user/project.git";
    let origin = r#"[remote "origin"]"#;
    let config = ".git/config";
    f.file(config, &format!("{origin}\r\n  fetch = *\r\n  url = {url}"));
    assert_eq!(f.yes(&[])["repository"]["url"], url);
    for prefix in [
        format!("{origin}\n  fetch = *\n  # comment"),
        format!("{origin}\n  a\n  b\n{origin}"),
        format!("  {origin}"),
        format!("{origin}\n[remote \"other\"]"),
    ] {
        f.file(config, &format!("{prefix}\n  url = {url}"));
        assert!(f.yes(&[]).get("repository").is_none(), "{prefix}");
    }
    for truncated in [origin.to_owned(), format!("{origin}\n")] {
        f.file(config, &truncated);
        let cfg = f.config(&[], &[]);
        let error = prepare(&f.root, &cfg, false, |_, _| unreachable!()).unwrap_err();
        let expected = "Cannot read properties of undefined (reading 'match')";
        assert_eq!(error, expected);
        assert!(!f.root.join("package.json").exists());
    }
}

// npm/cli 7acc3775 node_modules/init-package-json/lib/init-package-json.js
// extras runs normalizeData after getName and before the first write.
#[test]
fn automatic_init_validates_existing_names_after_applying_the_template() {
    let f = Fixture::new("demo");
    let cfg = f.config(&[], &[]);
    let path = f.root.join("package.json");
    let invalid = ["foo/bar", "node_modules", "favicon.ico", "app@1", ".x"];
    for name in invalid {
        let pkg = json!({"name":name,"version":"1.0.0"});
        f.existing(pkg.clone());
        let error = prepare(&f.root, &cfg, false, |_, _| unreachable!()).unwrap_err();
        assert_eq!(error, format!("Invalid name: \"{name}\""));
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, pkg);
    }
    f.existing(json!({"name":"node-extra.js"}));
    assert_eq!(f.yes(&[])["name"], "extra");
}

// npm/cli 7acc3775 node_modules/promzard/lib/index.js #makePrompt and
// init-package-json/lib/default-input.js pass license and type as defaults.
#[test]
fn non_string_prompt_defaults_are_distinct_from_yes_mode() {
    let f = Fixture::new("demo");
    for value in [
        json!(true),
        json!(4),
        json!([]),
        json!(["MIT"]),
        json!({"type":"MIT"}),
    ] {
        f.existing(json!({"license":value,"type":value}));
        let pkg = f.interactive(&[], &[]);
        assert!(pkg.get("license").is_none());
        assert_eq!(pkg["type"], "");
        let yes = f.yes(&[]);
        assert_eq!(yes["license"], value);
        assert_eq!(yes["type"], value);
    }
    let defaults = json!({"license":{"default":"MIT"},"type":{"default":"module"}});
    f.existing(defaults);
    let prompted = f.interactive(&[], &[]);
    assert_eq!(prompted["license"], "MIT");
    assert_eq!(prompted["type"], "module");
}

// npm/cli 7acc3775 promzard #makePrompt applies options.default || d
// before read/dist/commonjs/read.js checks the default's type.
#[test]
fn prompt_options_validate_only_truthy_defaults_before_reading() {
    let f = Fixture::new("demo");
    let cfg = f.config(&[], &[]);
    for (default, expected) in [(json!(123), "123"), (json!(0), ""), (json!(false), "")] {
        f.existing(json!({"type":{"default":default}}));
        let prompted = f.interactive(&[], &[]);
        assert_eq!(prompted["type"], expected);
    }
    for key in ["license", "type"] {
        for value in [json!(true), json!(["MIT"]), json!({})] {
            let option = json!({"default":value});
            f.existing(json!({(key):option}));
            let err = prepare(&f.root, &cfg, true, |label, _| {
                assert_ne!(label, key);
                Ok(String::new())
            })
            .unwrap_err();
            assert_eq!(err, "default value must be string or number");
            assert_eq!(f.yes(&[])[key], option);
        }
    }
}
