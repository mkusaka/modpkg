//! Translated from npm/cli workspaces/config/test/definitions/{index,definitions}.js.
use modpkg_config::{Config, Source, flatten};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn apply(obj: &mut Value, flat: &mut Value) {
    flatten(obj.as_object_mut().unwrap(), flat.as_object_mut().unwrap());
}
fn flat(mut obj: Value) -> Value {
    let mut out = json!({});
    apply(&mut obj, &mut out);
    out
}

#[test]
fn defaults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
        ("NODE_ENV".into(), "production".into()),
    ]);
    let cfg = Config::load_from(root, &env, &BTreeMap::new(), None).unwrap();
    let defaults = &cfg.display_layers()[&Source::Default];
    assert_eq!(defaults["registry"], "https://registry.npmjs.org/");
    assert_eq!(defaults["init-module"], json!(root.join(".npm-init.js")));
    assert_eq!(
        defaults["global-ignore-file"],
        json!(root.join("etc").join("npmignore"))
    );
    assert_eq!(defaults["omit"], json!(["dev"]));
    assert_eq!(defaults["allow-scripts"], "");
    assert_eq!(defaults["strict-allow-scripts"], false);
    assert_eq!(defaults["dangerously-allow-all-scripts"], false);
    assert_eq!(defaults["allow-directory"], "all");
    assert_eq!(defaults["allow-file"], "all");
    assert_eq!(defaults["allow-remote"], "none");
    assert_eq!(defaults["allow-git"], "none");
}

#[test]
fn source_policies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let env = BTreeMap::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    let load = |key: &str, value: &str| {
        Config::load_from(
            root,
            &env,
            &BTreeMap::from([(key.to_owned(), value.to_owned())]),
            None,
        )
    };
    for (key, dest, default) in [
        ("allow-git", "allowGit", "none"),
        ("allow-remote", "allowRemote", "none"),
        ("allow-file", "allowFile", "all"),
        ("allow-directory", "allowDirectory", "all"),
    ] {
        for choice in ["all", "none", "root"] {
            let cfg = load(key, choice).unwrap();
            assert_eq!(cfg.get(key), Some(choice));
            assert_eq!(cfg.display_layers()[&Source::Default][key], default);
            assert_eq!(flat(json!({(key):choice})), json!({(dest):choice}));
        }
        for invalid in ["", "true", "false", "any", "root\n\nall"] {
            let error = load(key, invalid).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        }
    }
    let mut env = env;
    env.insert("npm_config_allow_file".into(), "malformed".into());
    std::fs::write(
        root.join(".npmrc"),
        "allow-file=none\nallow-directory=bogus\n",
    )
    .unwrap();
    let cfg = Config::load_from(root, &env, &BTreeMap::new(), None).unwrap();
    assert_eq!(cfg.get("allow-file"), Some("none"));
    assert_eq!(cfg.get("allow-directory"), None);
    assert!(
        cfg.save(
            Source::Project,
            &BTreeMap::from([("allow-file".into(), "bad".into())])
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".npmrc")).unwrap(),
        "allow-file=none\nallow-directory=bogus\n"
    );
}

#[test]
fn scripts() {
    let defaults = &Config::default().display_layers()[&Source::Default];
    assert_eq!(defaults["allow-scripts"], "");
    for (raw, expected) in [
        (json!(""), json!([])),
        (
            json!("canvas, sharp ,sqlite3"),
            json!(["canvas", "sharp", "sqlite3"]),
        ),
        (json!("  canvas , , sharp  "), json!(["canvas", "sharp"])),
        (json!(["canvas", "sharp"]), json!(["canvas", "sharp"])),
        (
            json!(["canvas",42,null,{"name":"sharp"},"sqlite3"]),
            json!(["canvas", "sqlite3"]),
        ),
        (
            json!(["canvas,sharp", "sqlite3"]),
            json!(["canvas", "sharp", "sqlite3"]),
        ),
        (json!(null), json!([])),
    ] {
        assert_eq!(
            flat(json!({"allow-scripts":raw})),
            json!({"allowScripts":expected})
        );
    }
    for (key, dest) in [
        ("strict-allow-scripts", "strictAllowScripts"),
        (
            "dangerously-allow-all-scripts",
            "dangerouslyAllowAllScripts",
        ),
    ] {
        assert_eq!(defaults[key].as_bool(), Some(false));
        assert_eq!(flat(json!({(key):true})), json!({(dest):true}));
    }
}

#[test]
fn access() {
    for (value, expected) in [
        (json!("private"), json!("restricted")),
        (json!("public"), json!("public")),
        (json!("restricted"), json!("restricted")),
        (Value::Null, Value::Null),
    ] {
        assert_eq!(flat(json!({"access":value})), json!({"access":expected}));
    }
}

#[test]
fn option_names() {
    for (input, expected) in [
        (json!({"prefer-online":true}), json!({"preferOnline":true})),
        (json!({"tag":"next"}), json!({"defaultTag":"next"})),
        (json!({"fetch-timeout":123}), json!({"timeout":123})),
        (json!({"maxsockets":123}), json!({"maxSockets":123})),
        (json!({"loglevel":"silent"}), json!({"silent":true})),
        (
            json!({"lockfile-version":"3"}),
            json!({"lockfileVersion":3}),
        ),
        (
            json!({"legacy-bundling":true}),
            json!({"installStrategy":"nested"}),
        ),
        (
            json!({"global-style":true}),
            json!({"installStrategy":"shallow"}),
        ),
        (json!({"cache-min":123}), json!({})),
        (json!({"cache-min":9999}), json!({"preferOffline":true})),
        (json!({"cache-max":10342}), json!({})),
        (json!({"cache-max":0}), json!({"preferOnline":true})),
        (
            json!({"noproxy":["1.2.3.4,2.3.4.5","3.4.5.6"]}),
            json!({"noProxy":"1.2.3.4,2.3.4.5,3.4.5.6"}),
        ),
        (
            json!({"noproxy":"1.2.3.4,2.3.4.5,3.4.5.6"}),
            json!({"noProxy":"1.2.3.4,2.3.4.5,3.4.5.6"}),
        ),
    ] {
        assert_eq!(flat(input), expected);
    }
    for scope in ["asdf", "@asdf"] {
        assert_eq!(
            flat(json!({"scope":scope})),
            json!({"scope":"@asdf","projectScope":"@asdf"})
        );
    }
    for flag in [true, false] {
        assert_eq!(flat(json!({"strict-ssl":flag})), json!({"strictSSL":flag}));
        assert_eq!(
            flat(json!({"package-lock":flag})),
            json!({"packageLock":flag})
        );
        assert_eq!(
            flat(json!({"package-lock-only":flag,"package-lock":false})),
            json!({"packageLock":flag,"packageLockOnly":flag})
        );
    }
    let mut auth = json!({"auth-type":"web","otp":123456});
    let mut result = json!({});
    apply(&mut auth, &mut result);
    assert_eq!(auth, json!({"auth-type":"legacy","otp":123456}));
    assert_eq!(result, json!({"authType":"legacy","otp":123456}));
}

#[test]
fn retry_options() {
    for (key, field) in [
        ("fetch-retries", "retries"),
        ("fetch-retry-factor", "factor"),
        ("fetch-retry-maxtimeout", "maxTimeout"),
        ("fetch-retry-mintimeout", "minTimeout"),
    ] {
        assert_eq!(flat(json!({(key):99})), json!({"retry":{(field):99}}));
    }
}
#[test]
fn search_options() {
    for (key, field, value) in [
        ("description", "description", json!("test description")),
        ("searchexclude", "exclude", json!("test search exclude")),
        ("searchlimit", "limit", json!(99)),
        ("searchstaleness", "staleness", json!(99)),
    ] {
        let mut expected = json!({"search":{"limit":20}});
        expected["search"][field] = value.clone();
        assert_eq!(flat(json!({(key):value})), expected);
    }
    assert_eq!(
        flat(json!({"searchopts":"a=b&b=c"})),
        json!({"search":{"limit":20,"opts":{"a":"b","b":"c"}}})
    );
    assert_eq!(
        flat(json!({"searchopts":"a=foo+bar&a=%26"}))["search"]["opts"]["a"],
        json!(["foo bar", "&"])
    );
}

#[test]
fn omit() {
    for (mut obj, omit, include) in [
        (json!({"also":"ignored"}), json!([]), json!([])),
        (json!({"also":"development"}), json!([]), json!(["dev"])),
        (
            json!({"also":"development","omit":["dev","optional"]}),
            json!(["optional"]),
            json!(["dev"]),
        ),
        (json!({"include":["dev"]}), json!([]), json!(["dev"])),
        (
            json!({"include":["dev"],"omit":["dev","optional"]}),
            json!(["optional"]),
            json!(["dev"]),
        ),
        (json!({"only":"asdf"}), json!([]), json!([])),
        (json!({"only":"prod"}), json!(["dev"]), json!([])),
        (
            json!({"only":"prod","include":["dev"]}),
            json!([]),
            json!(["dev"]),
        ),
        (json!({"optional":null}), json!([]), json!([])),
        (json!({"optional":true}), json!([]), json!(["optional"])),
        (json!({"optional":false}), json!(["optional"]), json!([])),
        (json!({"production":true}), json!(["dev"]), json!([])),
        (json!({"production":false}), json!([]), json!(["dev"])),
        (
            json!({"production":true,"include":["dev"]}),
            json!([]),
            json!(["dev"]),
        ),
        (json!({"dev":true}), json!([]), json!(["dev"])),
    ] {
        let mut result = json!({});
        apply(&mut obj, &mut result);
        assert_eq!(result, json!({"omit":omit}));
        assert_eq!(obj["include"], include);
        assert_eq!(obj["omit"], omit);
    }
    let env = BTreeMap::from([("NODE_ENV".into(), "production".into())]);
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::load_from(dir.path(), &env, &BTreeMap::new(), None).unwrap();
    assert_eq!(
        cfg.display_layers()[&Source::Default]["omit"],
        json!(["dev"])
    );
}

#[test]
fn save_type() {
    for (kind, other) in [
        ("dev", "prod"),
        ("prod", "dev"),
        ("peer", "optional"),
        ("optional", "peer"),
    ] {
        let key = format!("save-{kind}");
        let mut result = json!({});
        for enabled in [false, true, false] {
            apply(&mut json!({(key.clone()):enabled}), &mut result);
            assert_eq!(
                result,
                if enabled {
                    json!({"saveType":kind})
                } else {
                    json!({})
                }
            );
        }
        result = json!({"saveType":other});
        apply(&mut json!({(key.clone()):false}), &mut result);
        assert_eq!(result["saveType"], other);
        for _ in 0..2 {
            apply(&mut json!({(key.clone()):true}), &mut result);
            assert_eq!(
                result["saveType"],
                if matches!(kind, "optional" | "peer") {
                    "peerOptional"
                } else {
                    kind
                }
            );
        }
        apply(&mut json!({(key.clone()):false}), &mut result);
        assert_eq!(
            result,
            if matches!(kind, "optional" | "peer") {
                json!({"saveType":other})
            } else {
                json!({})
            }
        );
    }
    for flag in [true, false] {
        assert_eq!(
            flat(json!({"save-bundle":flag})),
            json!({"saveBundle":flag})
        );
        assert_eq!(
            flat(json!({"save-exact":flag,"save-prefix":"~1.2.3"})),
            json!({"savePrefix":if flag{""}else{"~1.2.3"}})
        );
    }
    assert_eq!(
        flat(json!({"save-peer":true,"save-bundle":true}))["saveBundle"],
        false
    );
}

#[test]
fn location_and_workspaces() {
    for (global, location) in [(true, "user"), (false, "user"), (false, "global")] {
        let mut obj = json!({"global":global,"location":location});
        let mut result = json!({});
        apply(&mut obj, &mut result);
        let enabled = global || location == "global";
        assert_eq!(
            result,
            json!({"global":enabled,"location":if enabled{"global"}else{"user"}})
        );
        assert_eq!(obj, json!({"global":global,"location":location}));
    }
    for (value, expected) in [
        (json!(["a"]), true),
        (json!(null), true),
        (json!(false), false),
    ] {
        assert_eq!(
            flat(json!({"workspaces":value}))["workspacesEnabled"],
            expected
        );
    }
}

#[test]
fn flatten_layers() {
    let mut result = flat(
        json!({"save-exact":true,"save-prefix":"ignored","save-dev":true,"@foobar:registry":"https://foo.bar.com/","//foo.bar.com:_authToken":"test-value","userconfig":"/path/to/.npmrc"}),
    );
    let mut expected = json!({"saveType":"dev","savePrefix":"","@foobar:registry":"https://foo.bar.com/","//foo.bar.com:_authToken":"test-value"});
    assert_eq!(result, expected);
    apply(&mut json!({"save-dev":false}), &mut result);
    expected.as_object_mut().unwrap().remove("saveType");
    assert_eq!(result, expected);
}
