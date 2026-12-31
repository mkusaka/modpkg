//! Translation of npm-pick-manifest/test/index.js, grouped by selector behavior.
use modpkg_npm_pick_manifest::{Options, pick_manifest, timestamp};
use serde_json::{Value, json};

fn versions(keys: &[&str]) -> Value {
    let mut p = json!({"versions":{}});
    for k in keys {
        p["versions"][k] = json!({"version":k});
    }
    p
}
fn version(p: &Value, w: &str, o: &Options) -> String {
    pick_manifest(p, w, o).unwrap_or_else(|e| panic!("{w} {e}"))["version"]
        .as_str()
        .unwrap()
        .into()
}

// npm-pick-manifest 32e5062c lib/index.js passes the original name
// to npm-package-arg e63b9418 Result before inspecting versions.
#[test]
fn invalid_names_fail_before_selection_and_falsy_names_label_errors() {
    let opts = Options::default();
    let mut p = versions(&["1.0.0"]);
    for (name, label) in [
        (json!(42), "42"),
        (json!(true), "true"),
        (json!([]), ""),
        (json!(["a", "b"]), "a,b"),
        (json!({}), "[object Object]"),
    ] {
        p["name"] = name;
        let err = pick_manifest(&p, "", &opts).unwrap_err();
        assert_eq!(err.code, "EINVALIDPACKAGENAME");
        let raw = format!("{label}@latest");
        assert_eq!(
            err.message,
            format!(r#"Invalid package name "{label}" of package "{raw}": name must be a string."#)
        );
    }
    for (name, label) in [
        (json!(null), "null"),
        (json!(0), "0"),
        (json!(false), "false"),
    ] {
        p["name"] = name;
        assert_eq!(version(&p, "*", &opts), "1.0.0");
        let err = pick_manifest(&p, "missing", &opts).unwrap_err();
        assert_eq!(
            err.message,
            format!("No matching version found for {label}@missing.")
        );
    }
}

// npm-pick-manifest 32e5062c lib/index.js ETARGET and E403 enumerate
// Object.keys(packument.versions) including non-version index keys.
#[test]
fn failed_selection_lists_index_keys_before_version_strings() {
    let mut p = versions(&["1.0.0", "4", "01", "2", "4294967295", "4294967294"]);
    p["name"] = json!("demo");
    p["policyRestrictions"] = json!({"versions":{"1.0.0":true}});
    let options = Options::default();
    for (wanted, code) in [("missing", "ETARGET"), ("1.0.0", "E403")] {
        let err = pick_manifest(&p, wanted, &options).unwrap_err();
        assert_eq!(err.code, code);
        let expected = ["2", "4", "4294967294", "1.0.0", "01", "4294967295"];
        assert_eq!(err.versions, expected);
    }
    p["versions"] = json!([{}, {}]);
    let err = pick_manifest(&p, "missing", &options).unwrap_err();
    assert_eq!(err.versions, ["0", "1"]);
}

// npm/npm-pick-manifest 32e5062c lib/index.js checks allEntries
// after isBefore and before semver.satisfies rejects array indexes.
#[test]
fn array_version_indexes_count_only_when_visible_at_the_cutoff() {
    let mut opts = Options {
        before: timestamp("2024-01-01"),
        ..Default::default()
    };
    let mut p = json!({"name":"demo","versions":[{},{}]});
    let failed = |p: &Value, opts: &Options| pick_manifest(p, "*", opts).unwrap_err();
    assert_eq!(failed(&p, &opts).code, "ETARGET");
    p["time"] = json!({"0":"2030-01-01","1":"2030-01-01"});
    let err = failed(&p, &opts);
    assert_eq!(err.code, "ENOVERSIONS");
    assert_eq!(err.versions, ["0", "1"]);
    p["time"]["1"] = json!("2024-01-01");
    assert_eq!(failed(&p, &opts).code, "ETARGET");

    let staged = json!({"stagedVersions":{"versions":[{}]}});
    assert_eq!(failed(&staged, &opts).code, "ENOVERSIONS");
    opts.include_staged = true;
    assert_eq!(failed(&staged, &opts).code, "ETARGET");
    let restricted = json!({"policyRestrictions":{"versions":[{}]}});
    assert_eq!(failed(&restricted, &opts).code, "ETARGET");
}

// npm/npm-pick-manifest 32e5062c lib/index.js uses Object.entries
// before semver filtering and Object.keys for diagnostic versions.
#[test]
fn string_version_tables_use_utf16_indices_for_history_and_errors() {
    let failed = |p: &Value, opts: &Options| pick_manifest(p, "*", opts).unwrap_err();
    let mut opts = Options::default();
    let mut p = json!({"name":"demo","versions":"😀","time":{"0":"bad"}});
    let err = failed(&p, &opts);
    assert_eq!(err.code, "ETARGET");
    assert_eq!(err.versions, ["0", "1"]);
    p["time"]["1"] = json!("bad");
    let err = failed(&p, &opts);
    assert_eq!(err.code, "ENOVERSIONS");
    assert_eq!(err.versions, ["0", "1"]);

    let staged = json!({"stagedVersions":{"versions":"x"}});
    assert_eq!(failed(&staged, &opts).code, "ENOVERSIONS");
    opts.include_staged = true;
    assert_eq!(failed(&staged, &opts).code, "ETARGET");
    let restricted = json!({"policyRestrictions":{"versions":"x"}});
    assert_eq!(failed(&restricted, &opts).code, "ETARGET");

    let mut large = json!({"name":"demo","versions":"x".repeat(4097),"time":{}});
    for i in 0..4096 {
        large["time"][i.to_string()] = json!("bad");
    }
    let err = failed(&large, &opts);
    assert_eq!(err.code, "ETARGET");
    assert_eq!(err.versions.len(), 4096);
}

// npm/npm-pick-manifest 32e5062c lib/index.js recurses for a tag
// published after the cutoff and throws ENOVERSIONS inside that call.
#[test]
fn tag_cutoff_errors_distinguish_empty_history_from_no_match() {
    let opts = Options {
        before: timestamp("2024-01-01"),
        ..Default::default()
    };
    let mut p = versions(&["2.0.0"]);
    p["dist-tags"] = json!({"latest":"2.0.0"});
    p["time"] = json!({"2.0.0":"2025-01-01"});
    for (selector, expected) in [("latest", "<=2.0.0"), ("*", "*"), ("", "")] {
        let err = pick_manifest(&p, selector, &opts).unwrap_err();
        assert_eq!(err.code, "ENOVERSIONS");
        assert_eq!(err.wanted, expected);
    }
    p["versions"]["3.0.0"] = json!({"version":"3.0.0"});
    let err = pick_manifest(&p, "latest", &opts).unwrap_err();
    assert_eq!(err.code, "ETARGET");
    assert_eq!(err.wanted, "latest");
}

// npm/npm-pick-manifest 32e5062c lib/index.js resolves the generated
// <= selector even when the dist-tag metadata is malformed.
#[test]
fn tag_cutoff_revalidates_the_generated_range() {
    let mut p = versions(&["1.0.0"]);
    p["name"] = json!("demo");
    p["dist-tags"] = json!({"latest":"next", "preview":"2.x"});
    p["time"] = json!({"next":"2025-01-01", "2.x":"2025-01-01"});
    let opts = Options {
        before: timestamp("2024-01-01"),
        ..Default::default()
    };
    let err = pick_manifest(&p, "latest", &opts).unwrap_err();
    assert_eq!(err.code, "EINVALIDTAGNAME");
    assert!(err.message.contains("demo@<=next"));
    assert_eq!(version(&p, "preview", &opts), "1.0.0");
}

// Extend npm-pick-manifest 32e5062c test/index.js:279-290.
#[test]
fn exact_versions_trim_before_the_semver_length_limit() {
    let p = versions(&["1.0.0", "2.0.0"]);
    let opts = Options::default();
    for wanted in [
        format!("{}1.0.0 ", " ".repeat(250)),
        format!("{}1.0.0 ", " ".repeat(251)),
        format!("{}=v1.0.0 ", "\u{feff}".repeat(256)),
    ] {
        assert_eq!(version(&p, &wanted, &opts), "1.0.0");
    }
}

#[test]
fn selectors() {
    let mut p = versions(&["1.0.0", "1.0.1", "1.0.2", "2.0.0"]);
    p["dist-tags"] = json!({"foo":"1.0.1"});
    let d = Options::default();
    for (w, result) in [
        ("^1.0.0", "1.0.2"),
        ("~1.0.0", "1.0.2"),
        (">=1.0.0 <2", "1.0.2"),
        ("=1.0.0", "1.0.0"),
        ("1.0.0", "1.0.0"),
        ("foo", "1.0.1"),
        ("  1.0.0 ", "1.0.0"),
        ("== 1.0.0 || foo", "1.0.0"),
    ] {
        assert_eq!(version(&p, w, &d), result);
    }
    assert!(
        pick_manifest(&p, "!?!?!?!", &d)
            .unwrap_err()
            .message
            .contains("Invalid tag name")
    );
    assert!(
        pick_manifest(&p, "file://foo.tar.gz", &d)
            .unwrap_err()
            .message
            .contains("Only tag, version, and range are supported")
    );
    p["dist-tags"]["latest"] = "1.0.0".into();
    let o = Options {
        default_tag: "foo".into(),
        ..Options::default()
    };
    assert_eq!(version(&p, "^1.0.0", &o), "1.0.1");
    assert_eq!(version(&p, "^2.0.0", &o), "2.0.0");
    assert_eq!(version(&p, "^1.0.0", &d), "1.0.0");
}
#[test]
fn invalid_and_absent_versions() {
    let d = Options::default();
    let p = json!({"versions":{"1.0.0":{"version":"1.0.0"},"lol ok":{"version":"1.0.1"}}});
    assert_eq!(version(&p, "^1.0.0", &d), "1.0.0");
    assert_eq!(pick_manifest(&p, "^1.0.1", &d).unwrap_err().code, "ETARGET");
    assert_eq!(
        pick_manifest(&versions(&["1.0.0", "2.0.0", "2.0.5"]), "^2.1.0", &d)
            .unwrap_err()
            .code,
        "ETARGET"
    );
    for p in [
        json!({}),
        versions(&[]),
        json!({"versions":{},"policyRestrictions":{"versions":{}}}),
    ] {
        assert_eq!(
            pick_manifest(&p, "^1.0.0", &d).unwrap_err().code,
            "ENOVERSIONS"
        );
    }
    assert!(
        pick_manifest(&json!({"name":"package"}), "1.1.1", &d)
            .unwrap_err()
            .message
            .contains("No matching version found")
    );
}
// npm/npm-pick-manifest 32e5062c test/index.js:124-146 and lib/index.js
// restricted[picked.version] with non-string JSON property keys.
#[test]
fn policy_lookup_coerces_the_selected_version_like_a_property_key() {
    let options = Options::default();
    for (entry, key) in [
        (json!({}), "undefined"),
        (json!({"version":null}), "null"),
        (json!({"version":false}), "false"),
        (json!({"version":2}), "2"),
        (json!({"version":1e-6}), "0.000001"),
        (json!({"version":["1.0.0"]}), "1.0.0"),
        (json!({"version":{}}), "[object Object]"),
    ] {
        let mut pack = json!({
            "name": "demo", "versions": {"1.0.0":entry},
            "policyRestrictions": {"versions": {(key): {}}, "message": "blocked"}
        });
        let error = pick_manifest(&pack, "1.0.0", &options).unwrap_err();
        assert_eq!(error.code, "E403", "{key}");
        assert!(error.message.ends_with("\nblocked"));
        pack["policyRestrictions"]["versions"][key] = Value::Null;
        assert_eq!(pick_manifest(&pack, "1.0.0", &options).unwrap(), entry);
    }
}

// npm/npm-pick-manifest 32e5062c lib/index.js builds the same pckg
// label for policy errors and missing versions, even on undated entries.
#[test]
fn policy_errors_include_the_same_cutoff_as_missing_targets() {
    let mut p = versions(&["1.0.0"]);
    p["name"] = json!("demo");
    p["policyRestrictions"] = json!({"versions":{"1.0.0":{}},"message":"blocked"});
    for before in [timestamp("2024-01-01"), Some(i64::MAX)] {
        let opts = Options {
            before,
            ..Default::default()
        };
        let missing = pick_manifest(&p, "3.0.0", &opts).unwrap_err();
        let blocked = pick_manifest(&p, "1.0.0", &opts).unwrap_err();
        assert_eq!(blocked.code, "E403");
        let suffix = missing
            .message
            .strip_prefix("No matching version found for demo@3.0.0")
            .unwrap()
            .strip_suffix('.')
            .unwrap();
        assert!(suffix.starts_with(" with a date before "));
        assert_eq!(
            blocked.message,
            format!("Could not download demo@1.0.0{suffix} due to policy violations:\nblocked")
        );
    }
}

#[test]
fn policy_restrictions() {
    let d = Options::default();
    let mut p = versions(&["1.0.0", "2.0.0", "2.0.5"]);
    p["dist-tags"] = json!({"latest":"2.1.0"});
    p["policyRestrictions"] = versions(&["2.1.0"]);
    for w in ["2", "", "1 || 2"] {
        assert_eq!(version(&p, w, &d), "2.0.5");
    }
    // npm/npm-pick-manifest 32e5062c test/index.js:124-146.
    for (message, expected) in [
        (None, "undefined"),
        (Some(Value::Null), "null"),
        (Some(json!("")), ""),
        (Some(json!("blocked")), "blocked"),
        (Some(json!(false)), "false"),
        (Some(json!(["a", null, {}])), "a,,[object Object]"),
    ] {
        if let Some(value) = message {
            p["policyRestrictions"]["message"] = value;
        }
        let err = pick_manifest(&p, "2.1.0", &d).unwrap_err();
        assert_eq!(err.code, "E403");
        assert_eq!(
            err.message,
            format!("Could not download undefined@2.1.0 due to policy violations:\n{expected}")
        );
    }
    p["policyRestrictions"] = versions(&["2.1.0", "2.1.5"]);
    assert_eq!(pick_manifest(&p, "2.1", &d).unwrap_err().code, "E403");
    p["versions"].as_object_mut().unwrap().shift_remove("1.0.0");
    p["dist-tags"] = json!({"latest":"2.0.5","borked":"2.1.5"});
    p["policyRestrictions"] = versions(&["1.0.0", "2.1.0", "2.1.5"]);
    for w in ["1", "borked"] {
        assert_eq!(pick_manifest(&p, w, &d).unwrap_err().code, "E403");
    }
}
// npm/npm-pick-manifest 32e5062c lib/index.js defaultVer shortcut
// accepts a prerelease only for the wildcard or a matching explicit range.
#[test]
fn default_shortcut_checks_avoid_and_reuses_the_range_on_fallback() {
    let mut p = versions(&["1.0.0", "2.0.0", "2.0.0-beta.1"]);
    for (tag, other, range) in [
        ("2.0.0-beta.1", "2.0.0", "2.0.0"),
        ("1.0.0", "2.0.0", "1.0.0"),
        ("2.0.0", "1.0.0", "2.0.0"),
    ] {
        p["dist-tags"] = json!({"latest":tag});
        let defaults = Options::default();
        assert_eq!(version(&p, "*", &defaults), tag);
        assert_eq!(version(&p, ">=1", &defaults), range);
        assert_eq!(version(&p, "1.x", &defaults), "1.0.0");
        let skip = Options {
            avoid: Some(tag.into()),
            ..defaults
        };
        assert_eq!(version(&p, "*", &skip), other);
    }
}

// npm/npm-pick-manifest 32e5062c lib/index.js versions[ver] and
// versions[defaultVer] use JS property keys for exact and wildcard picks.
#[test]
fn singleton_tag_keys_lookup_one_version_and_still_check_policy() {
    let opts = Options::default();
    let mut p = versions(&["1.0.0", "2.0.0"]);
    for tag in [json!(["1.0.0"]), json!([["1.0.0"]])] {
        p["dist-tags"] = json!({"latest":tag});
        for selector in ["latest", "*", ""] {
            assert_eq!(version(&p, selector, &opts), "1.0.0");
        }
    }
    p["policyRestrictions"] = versions(&["1.0.0"]);
    assert_eq!(pick_manifest(&p, "latest", &opts).unwrap_err().code, "E403");
    assert_eq!(version(&p, "*", &opts), "2.0.0");
    p["dist-tags"] = json!({"latest":["1.0.0","2.0.0"]});
    let error = pick_manifest(&p, "latest", &opts).unwrap_err();
    assert_eq!(error.code, "ETARGET");
}

#[test]
fn default_tag_for_prereleases() {
    let mut p = versions(&["1.0.0-pre.0", "1.0.0-pre.1", "2.0.0-beta.0", "2.0.0-beta.1"]);
    p["dist-tags"] = json!({"latest":"1.0.0-pre.0","beta":"2.0.0-beta.0"});
    for w in ["*", ""] {
        assert_eq!(version(&p, w, &Options::default()), "1.0.0-pre.0");
        assert_eq!(
            version(
                &p,
                w,
                &Options {
                    default_tag: "beta".into(),
                    ..Default::default()
                }
            ),
            "2.0.0-beta.0"
        );
    }
}
#[test]
fn deprecated_fallback() {
    let mut p = versions(&["1.0.0", "1.0.1", "1.1.0", "2.0.0"]);
    p["versions"]["1.1.0"]["deprecated"] = "yes".into();
    assert_eq!(version(&p, "^1.0.0", &Options::default()), "1.0.1");
    assert_eq!(version(&p, "^1.1.0", &Options::default()), "1.1.0");
}
#[test]
fn before() {
    let mut p = versions(&["1.0.0", "2.0.0", "2.0.1", "3.0.0"]);
    p["dist-tags"] = json!({"latest":"3.0.0"});
    p["time"] = json!({"modified":"2018-01-03T00:00:00.000Z","created":"2018-01-01T00:00:00.000Z","1.0.0":"2018-01-01T00:00:00.000Z","2.0.0":"2018-01-02T00:00:00.000Z","2.0.1":"2018-01-03T00:00:00.000Z","2.0.2":"2018-01-03T00:00:00.123Z","3.0.0":"2018-01-04T00:00:00.000Z"});
    let mut o = Options {
        before: timestamp("2018-01-02"),
        ..Default::default()
    };
    for w in ["*", "latest", "^2"] {
        assert_eq!(version(&p, w, &o), "2.0.0");
    }
    assert_eq!(pick_manifest(&p, "3.0.0", &o).unwrap_err().code, "ETARGET");
    assert!(
        pick_manifest(&p, "^3", &o)
            .unwrap_err()
            .message
            .contains("with a date before")
    );
    o.before = timestamp("1918-01-02");
    assert_eq!(pick_manifest(&p, "", &o).unwrap_err().code, "ENOVERSIONS");
    o.before = timestamp("2018-01-03T00:00:00.000Z");
    assert_eq!(version(&p, "*", &o), "2.0.1");
    p["versions"]["2.0.2"] = json!({"version":"2.0.2"});
    assert_eq!(version(&p, "*", &o), "2.0.1");
}
#[test]
fn engines() {
    let mut p = json!({"dist-tags":{"latest":"1.5.0"},"versions":{}});
    for i in 0..=5 {
        let v = format!("1.{i}.0");
        p["versions"][&v] = json!({"version":v,"engines":{"node":format!(">={}",4+i*2)}});
    }
    p["versions"]["1.5.1"] = p["versions"]["1.5.0"].clone();
    for (n, expect) in [(14, 5), (12, 4), (10, 3), (8, 2), (6, 1), (4, 0), (1, 5)] {
        let o = Options {
            node_version: Some(if n == 1 {
                "1.2.3".into()
            } else {
                format!("{n}.0.0")
            }),
            ..Default::default()
        };
        assert_eq!(version(&p, "1.x", &o), format!("1.{expect}.0"));
    }
}
// Extend npm-pick-manifest 32e5062c test/index.js:437-468.
#[test]
fn falsy_markers_do_not_demote_or_block_published_versions() {
    let opts = Options {
        include_staged: true,
        ..Default::default()
    };
    for field in ["stagedVersions", "policyRestrictions"] {
        for marker in [json!(false), json!(0), json!(""), Value::Null] {
            let mut p = versions(&["1.0.0", "2.0.0"]);
            p["dist-tags"] = json!({"latest":"1.0.0"});
            p[field] = json!({"versions":{"1.0.0":marker}});
            assert_eq!(version(&p, "*", &opts), "1.0.0");

            p["dist-tags"] = json!({});
            p[field] = json!({"versions":{"2.0.0":marker}});
            assert_eq!(version(&p, "*", &opts), "2.0.0");
            assert_eq!(version(&p, "2.0.0", &opts), "2.0.0");

            p[field] = versions(&["2.0.0"]);
            assert_eq!(version(&p, "*", &opts), "1.0.0");
        }
    }
}

#[test]
fn staged() {
    let mut p = versions(&["1.0.0"]);
    p["dist-tags"] = json!({"latest":"1.0.0","borked":"2.0.0"});
    p["stagedVersions"] = versions(&["2.0.0"]);
    p["time"] = json!({"1.0.0":"2018-01-03T00:00:00.000Z"});
    let d = Options::default();
    let mut o = Options {
        include_staged: true,
        ..Default::default()
    };
    for opts in [&d, &o] {
        assert_eq!(version(&p, "1||2", opts), "1.0.0");
    }
    assert_eq!(version(&p, "2", &o), "2.0.0");
    o.before = timestamp("2018-01-01");
    assert_eq!(version(&p, "2", &o), "2.0.0");
    for w in ["2", "borked"] {
        assert_eq!(pick_manifest(&p, w, &d).unwrap_err().code, "ETARGET");
    }
}
#[test]
fn avoid() {
    let mut p = versions(&["1.0.0", "1.0.1", "1.0.2", "1.0.3", "2.0.0"]);
    p["name"] = "vulny".into();
    p["dist-tags"] = json!({"latest":"1.0.3"});
    let opts = |s: &str, strict| Options {
        avoid: Some(s.into()),
        avoid_strict: strict,
        ..Default::default()
    };
    assert_eq!(version(&p, "^1.0.0", &opts(">=1.0.3", false)), "1.0.2");
    assert_eq!(
        pick_manifest(&p, "^1.0.0", &opts("1.x", false)).unwrap(),
        json!({"version":"1.0.3","_shouldAvoid":true})
    );
    assert_eq!(version(&p, "^1.0.2", &opts("1.x >1.0.2", true)), "1.0.2");
    for (s, v, major) in [("1.x <1.0.3", "1.0.3", false), ("1.x", "2.0.0", true)] {
        assert_eq!(
            pick_manifest(&p, "1.0.2", &opts(s, true)).unwrap(),
            json!({"version":v,"_outsideDependencyRange":true,"_isSemVerMajor":major})
        );
    }
    let err = pick_manifest(&p, "^1.0.0", &opts("<3.0.0", true)).unwrap_err();
    assert_eq!(err.code, "ETARGET");
    assert_eq!(err.message, "No avoidable versions for vulny");
    assert_eq!(err.avoid.as_deref(), Some("<3.0.0"));
}

// npm/npm-pick-manifest 32e5062c lib/index.js avoidStrict checks
// truthiness on the initial result and again on each fallback.
#[test]
fn strict_avoid_observes_existing_markers_on_each_candidate() {
    let mut p = versions(&["1.0.0", "1.1.0", "2.0.0"]);
    let opts = Options {
        avoid_strict: true,
        ..Default::default()
    };
    p["versions"]["1.0.0"]["_shouldAvoid"] = json!("marked");
    assert_eq!(version(&p, "1.0.0", &Options::default()), "1.0.0");
    for (marker, expected) in [
        (json!(false), "1.1.0"),
        (json!(0), "1.1.0"),
        (json!(""), "1.1.0"),
        (json!("marked"), "2.0.0"),
        (json!({}), "2.0.0"),
    ] {
        p["versions"]["1.1.0"]["_shouldAvoid"] = marker;
        let result = pick_manifest(&p, "1.0.0", &opts).unwrap();
        assert_eq!(result["version"], expected);
        assert_eq!(result["_isSemVerMajor"], expected == "2.0.0");
    }
    p["dist-tags"] = json!({"latest":"1.0.0"});
    let err = pick_manifest(&p, "*", &opts).unwrap_err();
    assert_eq!(err.code, "ETARGET");
}

// npm/npm-pick-manifest 32e5062c lib/index.js avoidStrict runs before
// normalizeBin. Only the final choice contributes bin data and flags.
#[test]
fn strict_avoid_normalizes_only_the_replacement() {
    let mut p = versions(&["1.0.0", "1.1.0", "2.0.0"]);
    p["name"] = "demo".into();
    p["versions"]["1.0.0"]["bin"] = json!([false]);
    p["versions"]["1.1.0"]["bin"] = json!(["bin/one"]);
    p["versions"]["2.0.0"]["bin"] = json!(["bin/two"]);
    let original = p.clone();
    for (avoid, version, bin, major) in [
        ("1.0.0", "1.1.0", "one", false),
        ("1.x", "2.0.0", "two", true),
    ] {
        let opts = Options {
            avoid: Some(avoid.into()),
            avoid_strict: true,
            ..Default::default()
        };
        let result = pick_manifest(&p, "1.0.0", &opts).unwrap();
        assert_eq!(result["version"], version);
        assert_eq!(result["bin"], json!({(bin):format!("bin/{bin}")}));
        assert_eq!(result["_outsideDependencyRange"], true);
        assert_eq!(result["_isSemVerMajor"], major);
        assert_eq!(p, original);
    }
}

// npm/npm-pick-manifest 32e5062c test/index.js "normalize package bins"
// and npm-normalize-package-bin v6.0.0 normalizeArray.
#[test]
fn only_the_selected_bin_array_must_have_string_paths() {
    let opts = Options::default();
    let mut p = versions(&["1.0.0", "2.0.0"]);
    p["versions"]["1.0.0"]["bin"] = json!({"a":"./a","bad":42});
    for (item, received) in [
        (Value::Null, "null"),
        (json!(false), "type boolean (false)"),
        (json!(45), "type number (45)"),
        (json!(-0.0), "type number (-0)"),
        (json!(1e-7), "type number (1e-7)"),
        (json!(1e21), "type number (1e+21)"),
        (json!([]), "an instance of Array"),
        (json!({}), "an instance of Object"),
    ] {
        p["versions"]["2.0.0"]["bin"] = json!(["a", item, "b"]);
        let err = pick_manifest(&p, "*", &opts).unwrap_err();
        assert_eq!(err.code, "ERR_INVALID_ARG_TYPE");
        assert_eq!(
            err.message,
            format!(r#"The "path" argument must be of type string. Received {received}"#)
        );
        let older = pick_manifest(&p, "^1", &opts).unwrap();
        assert_eq!(older["bin"], json!({"a":"a"}));
    }
    p["versions"]["2.0.0"]["bin"] = json!(["./a", "bin/b"]);
    let selected = pick_manifest(&p, "*", &opts).unwrap();
    assert_eq!(selected["bin"], json!({"a":"a","b":"bin/b"}));
}

#[test]
fn package_bins() {
    for name in ["foobar", "@scope/foobar"] {
        let mut p = versions(&["1.0.0", "1.0.1", "1.0.2", "2.0.0"]);
        p["name"] = name.into();
        for m in p["versions"].as_object_mut().unwrap().values_mut() {
            m["name"] = name.into();
            m["bin"] = "./bin/foobar.js".into();
        }
        assert_eq!(
            pick_manifest(&p, "^1.0.0", &Options::default()).unwrap(),
            json!({"name":name,"version":"1.0.2","bin":{"foobar":"bin/foobar.js"}})
        );
    }
}

// Additional cases checked against npm/npm-pick-manifest 32e5062c, lib/index.js.
// pacote converts min-release-age to an inclusive millisecond cutoff.
#[test]
fn explicit_tags_bound_the_date_fallback_but_implicit_tags_do_not() {
    let mut p = versions(&["1.0.0", "1.1.0", "1.2.0", "2.0.0"]);
    p["name"] = "fixture".into();
    p["dist-tags"] = json!({"latest":"2.0.0","stable":"1.2.0","missing":"1.3.0"});
    p["time"] = json!({
        "1.0.0": "2026-02-28",
        "1.1.0": "2026-03-01T01:00:00+01:00",
        "1.2.0": "2026-03-01T00:00:00.001Z",
        "2.0.0": "2026-02-27"
    });
    let cutoff = timestamp("2026-03-02").unwrap() - 86_400_000;
    for default in ["latest", "stable"] {
        let o = Options {
            before: Some(cutoff),
            default_tag: default.into(),
            ..Default::default()
        };
        assert_eq!(version(&p, "", &o), "2.0.0");
        assert_eq!(version(&p, "*", &o), "2.0.0");
        assert_eq!(version(&p, "stable", &o), "1.1.0");
        assert_eq!(version(&p, "^1", &o), "1.1.0");
        for w in ["1.2.0", "missing", "absent"] {
            assert_eq!(pick_manifest(&p, w, &o).unwrap_err().code, "ETARGET");
        }
    }
    let mut opts = Options {
        before: Some(cutoff + 1),
        ..Default::default()
    };
    assert_eq!(version(&p, "stable", &opts), "1.2.0");
    opts.before = Some(cutoff - 1);
    assert_eq!(version(&p, "stable", &opts), "1.0.0");
}

// npm-pick-manifest v12.0.0 test/index.js,
// "accepts opts.before option to do date-based cutoffs", with partial ISO dates.
#[test]
fn year_and_month_release_dates_start_at_midnight_utc() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["dist-tags"] = json!({"latest":"1.1.0"});
    let opts = Options {
        before: timestamp("2026-03-01"),
        ..Default::default()
    };
    for (date, expected) in [
        ("2026", "1.1.0"),
        ("2026-03", "1.1.0"),
        ("2026-04", "1.0.0"),
        ("2026-00", "1.0.0"),
        ("2026-13", "1.0.0"),
    ] {
        p["time"] = json!({"1.1.0":date});
        for selector in ["*", "latest", "^1"] {
            assert_eq!(version(&p, selector, &opts), expected, "{date} {selector}");
        }
    }
}

// npm-pick-manifest 32e5062c test/index.js,
// "accepts opts.before option to do date-based cutoffs". Compare Date.parse
// at and one millisecond before a partial date with an explicit time zone.
#[test]
fn partial_iso_dates_keep_their_time_and_offset() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    for (date, cutoff) in [
        ("2026T00:00Z", 1_767_225_600_000),
        ("+002026", 1_767_225_600_000),
        ("+002026-03", 1_772_323_200_000),
        ("+002026-03-01T00:00:00Z", 1_772_323_200_000),
        ("+002026-03-01T24:00Z", 1_772_409_600_000),
        ("+002026-02-31T00:00Z", 1_772_496_000_000),
        ("2026-03t04:00:01.000+0400", 1_772_323_201_000),
        ("2024-02T24:00:00Z", 1_706_832_000_000),
        ("2026T00:00:00+02:30", 1_767_216_600_000),
    ] {
        p["time"] = json!({"1.1.0":date});
        let mut opts = Options {
            before: Some(cutoff),
            ..Default::default()
        };
        assert_eq!(version(&p, "*", &opts), "1.1.0", "{date}");
        opts.before = Some(cutoff - 1);
        assert_eq!(version(&p, "*", &opts), "1.0.0", "{date}");
    }
    for date in ["2026-13T00:00Z", "2026-00T00:00Z", "2026T00:60Z"] {
        p["time"] = json!({"1.1.0":date});
        assert_eq!(version(&p, "*", &Options::default()), "1.0.0", "{date}");
    }
}

// npm/npm-pick-manifest 32e5062c test/index.js "accepts opts.before
// option to do date-based cutoffs", extending new Date(before) to TimeClip.
#[test]
fn invalid_cutoffs_exclude_only_versions_with_release_times() {
    let mut p = versions(&["1.0.0", "2.0.0"]);
    p["name"] = "x".into();
    p["time"] = json!({"1.0.0":"1969-01-01","2.0.0":"1971-01-01"});
    let limit = 8_640_000_000_000_000;
    let mut opts = Options {
        before: Some(limit),
        ..Default::default()
    };
    assert_eq!(version(&p, "*", &opts), "2.0.0");
    for cutoff in [limit + 1, -limit - 1, i64::MIN] {
        opts.before = Some(cutoff);
        let missing = pick_manifest(&p, "*", &opts).unwrap_err();
        assert_eq!(missing.code, "ENOVERSIONS");
        let err = pick_manifest(&p, "2.0.0", &opts).unwrap_err();
        assert_eq!(err.code, "ETARGET");
        assert!(err.message.ends_with("with a date before Invalid Date."));
    }
    p["time"]["1.0.0"] = Value::Null;
    assert_eq!(version(&p, "*", &opts), "1.0.0");
}

// npm/npm-pick-manifest 32e5062c test/index.js "accepts opts.before
// option to do date-based cutoffs", at the last representable millisecond.
#[test]
fn a_tag_at_the_date_limit_is_visible_only_at_the_inclusive_boundary() {
    let mut p = versions(&["1.0.0", "2.0.0"]);
    p["dist-tags"] = json!({"latest":"2.0.0"});
    p["time"] = json!({
        "1.0.0":"2026-01-01",
        "2.0.0":"+275760-09-13T00:00:00.000Z"
    });
    let limit = 8_640_000_000_000_000;
    let mut opts = Options {
        before: Some(limit - 1),
        ..Default::default()
    };
    assert_eq!(version(&p, "*", &opts), "1.0.0");
    opts.before = Some(limit);
    assert_eq!(version(&p, "*", &opts), "2.0.0");
    p["time"]["2.0.0"] = "+275760-09-13T00:00:00.001Z".into();
    assert_eq!(version(&p, "*", &opts), "1.0.0");
}

#[test]
fn absent_and_malformed_release_times_have_distinct_outcomes() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["dist-tags"] = json!({"latest":"1.1.0"});
    p["time"] = json!({"1.1.0":"not-a-date"});
    for before in [None, timestamp("2026-03-01")] {
        let o = Options {
            before,
            ..Default::default()
        };
        for w in ["*", "latest", "^1"] {
            assert_eq!(version(&p, w, &o), "1.0.0");
        }
        assert_eq!(pick_manifest(&p, "1.1.0", &o).unwrap_err().code, "ETARGET");
        for date in [json!(""), Value::Null, json!(false), json!(0)] {
            let mut unknown = p.clone();
            unknown["time"]["1.1.0"] = date;
            assert_eq!(version(&unknown, "latest", &o), "1.1.0");
        }
    }
    p["time"]["1.0.0"] = "Sun, 01 Mar 2026 00:00:00 GMT".into();
    let opts = Options {
        before: timestamp("2026-03-01"),
        ..Default::default()
    };
    assert_eq!(version(&p, "*", &opts), "1.0.0");
    p["time"]["1.0.0"] = "invalid".into();
    let err = pick_manifest(&p, "*", &Options::default()).unwrap_err();
    assert_eq!(err.code, "ENOVERSIONS");
}

#[test]
fn absent_tag_and_null_manifest_cannot_create_a_successful_pick() {
    let mut p = versions(&["1.0.0"]);
    p["versions"][""] = json!({"version":"9.9.9"});
    let d = Options::default();
    assert_eq!(pick_manifest(&p, "absent", &d).unwrap_err().code, "ETARGET");
    p["dist-tags"] = json!({"latest":"1.0.0"});
    p["versions"]["1.0.0"] = Value::Null;
    for w in ["*", "latest", "1.0.0"] {
        assert_eq!(pick_manifest(&p, w, &d).unwrap_err().code, "ETARGET");
    }
}

// npm/npm-pick-manifest 32e5062c lib/index.js uses semver.rcompare
// after the policy and freshness checks, keeping the first tied entry.
#[test]
fn rounded_prerelease_ties_keep_listing_order_after_deprecation_checks() {
    let a = "1.0.0-9007199254740992.a";
    let b = "1.0.0-9007199254740993.b";
    let opts = Options::default();
    for [first, second] in [[a, b], [b, a]] {
        let mut p = versions(&[first, second]);
        assert_eq!(version(&p, ">=1.0.0-0", &opts), first);
        p["versions"][first]["deprecated"] = "old".into();
        assert_eq!(version(&p, ">=1.0.0-0", &opts), second);
    }
}

#[test]
fn ranking_is_stable_for_build_metadata_and_preserves_preference_order() {
    for keys in [["1.0.0+z", "1.0.0+a"], ["1.0.0+a", "1.0.0+z"]] {
        let p = versions(&keys);
        let (key, result) =
            modpkg_npm_pick_manifest::pick_manifest_with_key(&p, "*", &Options::default()).unwrap();
        assert_eq!(key, keys[0]);
        assert_eq!(result["version"], keys[0]);
    }
    let mut p = versions(&["1.0.0", "1.1.0", "1.2.0", "1.3.0", "1.4.0"]);
    p["versions"]["1.1.0"]["deprecated"] = "old".into();
    p["versions"]["1.2.0"]["engines"] = json!({"node":">24"});
    p["dist-tags"] = json!({"latest":"1.1.0"});
    p["stagedVersions"] = versions(&["1.5.0"]);
    p["policyRestrictions"] = versions(&["1.6.0"]);
    let opts = Options {
        include_staged: true,
        avoid: Some(">=1.3.0".into()),
        node_version: Some("20.0.0".into()),
        ..Default::default()
    };
    for (wanted, expected, avoided) in [
        ("*", "1.0.0", false),
        (">=1.1.0", "1.1.0", false),
        (">=1.2.0", "1.2.0", false),
        (">=1.4.0", "1.4.0", true),
        (">=1.5.0", "1.5.0", true),
    ] {
        let result = pick_manifest(&p, wanted, &opts).unwrap();
        assert_eq!(result["version"], expected);
        assert_eq!(result["_shouldAvoid"] == true, avoided);
    }
}

#[test]
fn zoned_cutoff_includes_the_exact_prerelease_time() {
    // Date.parse results used by npm-pick-manifest/lib/index.js isBefore.
    let mut p = versions(&["1.0.0", "2.0.0-beta.1", "2.0.0-beta.2"]);
    p["dist-tags"] = json!({"next":"2.0.0-beta.2"});
    for date in [
        "2020-05-06T10:21Z",
        "2020-05-06T03:21-07:00",
        "2020-05-06T03:21-0700",
        "2020-05-06T03:21:00-0700",
        "2020-05-06T03:21:00.000-0700",
        "2020-05-06T15:51:00.000+0530",
    ] {
        p["time"] = json!({"2.0.0-beta.2":date});
        let mut options = Options {
            before: Some(1_588_760_460_000),
            ..Default::default()
        };
        for selector in ["next", "2.0.0-beta.2", "^2.0.0-beta.1"] {
            assert_eq!(version(&p, selector, &options), "2.0.0-beta.2");
        }
        assert_eq!(version(&p, "*", &options), "1.0.0");
        options.before = Some(1_588_760_459_999);
        assert_eq!(version(&p, "next", &options), "2.0.0-beta.1");
        let err = pick_manifest(&p, "2.0.0-beta.2", &options).unwrap_err();
        assert_eq!(err.code, "ETARGET");
    }
}

// npm-pick-manifest 32e5062c lib/index.js isBefore uses Date.parse.
#[test]
fn end_of_day_times_roll_over_before_applying_the_cutoff() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["dist-tags"] = json!({"latest":"1.1.0"});
    for (date, cutoff) in [
        ("2024-02-29T24:00Z", 1_709_251_200_000),
        ("2024-02-29T24:00:00.000Z", 1_709_251_200_000),
        ("2024-02-29T24:00-0430", 1_709_267_400_000),
        ("2024-02-29T24:00:00-05:30", 1_709_271_000_000),
    ] {
        p["time"] = json!({"1.1.0":date});
        let mut opts = Options {
            before: Some(cutoff),
            ..Default::default()
        };
        for selector in ["latest", "1.1.0", "^1"] {
            assert_eq!(version(&p, selector, &opts), "1.1.0");
        }
        opts.before = Some(cutoff - 1);
        assert_eq!(version(&p, "latest", &opts), "1.0.0");
        let err = pick_manifest(&p, "1.1.0", &opts).unwrap_err();
        assert_eq!(err.code, "ETARGET");
    }
    for date in ["2024-02-29T24:00:00.001Z", "2024-02-29T24:00:01Z"] {
        p["time"] = json!({"1.1.0":date});
        assert_eq!(version(&p, "*", &Options::default()), "1.0.0");
    }
}

// npm/npm-pick-manifest 32e5062c test/index.js "accepts opts.before
// option to do date-based cutoffs", extended to V8 ISO day rollover.
#[test]
fn short_month_release_days_roll_forward_before_the_cutoff() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["dist-tags"] = json!({"latest":"1.1.0"});
    for (date, cutoff) in [
        ("2025-02-29", 1_740_787_200_000),
        ("2024-02-30T24:00Z", 1_709_337_600_000),
        ("2023-02-31T14:36:49.123-0400", 1_677_868_609_123),
        ("2026-04-31T12:30+01:30", 1_777_633_200_000),
    ] {
        p["time"] = json!({"1.1.0":date});
        let mut opts = Options {
            before: Some(cutoff),
            ..Default::default()
        };
        for selector in ["latest", "1.1.0", "^1"] {
            assert_eq!(version(&p, selector, &opts), "1.1.0");
        }
        opts.before = Some(cutoff - 1);
        assert_eq!(version(&p, "latest", &opts), "1.0.0");
        let err = pick_manifest(&p, "1.1.0", &opts).unwrap_err();
        assert_eq!(err.code, "ETARGET");
    }
    for date in [
        "2026-02-32",
        "2026-02-00",
        "2026-13-31",
        "2026-04-31T24:01Z",
    ] {
        p["time"] = json!({"1.1.0":date});
        assert_eq!(version(&p, "*", &Options::default()), "1.0.0");
    }
}

// npm/npm-pick-manifest 32e5062c lib/index.js isBefore uses Date.parse.
#[test]
fn date_only_utc_markers_keep_inclusive_midnight_cutoffs() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    for (date, cutoff) in [
        ("2026Z", 1_767_225_600_000),
        ("2026-03Z", 1_772_323_200_000),
        ("2026-03-01z", 1_772_323_200_000),
        ("2026-02-30Z", 1_772_409_600_000),
    ] {
        p["time"] = json!({"1.1.0":date});
        let mut opts = Options {
            before: Some(cutoff),
            ..Default::default()
        };
        assert_eq!(version(&p, "*", &opts), "1.1.0");
        opts.before = Some(cutoff - 1);
        assert_eq!(version(&p, "*", &opts), "1.0.0");
    }
    for date in ["2026-03-01ZZ", "2026-00Z", "2026-03-32Z"] {
        p["time"] = json!({"1.1.0":date});
        assert_eq!(version(&p, "*", &Options::default()), "1.0.0");
    }
}

#[test]
fn invalid_time_and_withdrawn_tag_have_distinct_fallback_rules() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["dist-tags"] = json!({"latest":"1.1.0"});
    p["time"] = json!({"1.1.0":"2020-05-06T03:21:60Z"});
    let opts = Options::default();
    for selector in ["*", "latest", "^1"] {
        assert_eq!(version(&p, selector, &opts), "1.0.0");
    }
    let err = pick_manifest(&p, "1.1.0", &opts).unwrap_err();
    assert_eq!(err.code, "ETARGET");

    // An explicit tag with a missing target is not a wildcard. Only an
    // out-of-window tag retries with a bounded range.
    p["versions"].as_object_mut().unwrap().shift_remove("1.1.0");
    p["time"]["1.1.0"] = "2020-05-06T10:21Z".into();
    assert_eq!(version(&p, "*", &opts), "1.0.0");
    let err = pick_manifest(&p, "latest", &opts).unwrap_err();
    assert_eq!(err.code, "ETARGET");
    let older = Options {
        before: timestamp("2020-05-01"),
        ..opts
    };
    assert_eq!(version(&p, "latest", &older), "1.0.0");
}

// npm/npm-pick-manifest 32e5062c test/index.js "matches skip deprecated
// versions" and "matches deprecated versions if we have to". Extend the
// two paths to registry metadata with non-string deprecation markers.
#[test]
fn deprecated_markers_follow_javascript_truthiness() {
    let mut pack = versions(&["1.0.0", "2.0.0"]);
    pack["name"] = json!("sample");
    pack["dist-tags"] = json!({"latest":"2.0.0"});
    let mut cases = Vec::new();
    for (marker, fallback) in [
        (json!(1), true),
        (json!(-3), true),
        (json!({}), true),
        (json!([]), true),
        (json!(true), true),
        (json!("yes"), true),
        (Value::Null, false),
        (json!(0), false),
        (json!(""), false),
        (json!(false), false),
    ] {
        pack["versions"]["2.0.0"]["deprecated"] = marker;
        let preferred = if fallback { "1.0.0" } else { "2.0.0" };
        for (wanted, expected) in [
            ("", preferred),
            ("*", preferred),
            (">=1", preferred),
            ("latest", "2.0.0"),
            ("2.0.0", "2.0.0"),
            ("^2", "2.0.0"),
        ] {
            let actual = version(&pack, wanted, &Options::default());
            assert_eq!(actual, expected, "{pack} {wanted}");
            cases.push(json!([pack, wanted, actual]));
        }
    }
    assert_eq!(cases.len(), 60);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
const pick = require('node:module').createRequire(process.argv[1])('npm-pick-manifest')
const assert = require('node:assert/strict')
for (const [pack, wanted, actual] of JSON.parse(process.argv[2])) {
  assert.equal(pick(pack, wanted).version, actual, JSON.stringify([pack, wanted]))
}
"#;
        let status = std::process::Command::new("node")
            .arg("-e")
            .arg(script)
            .arg(oracle)
            .arg(serde_json::to_string(&cases).unwrap())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

// npm-normalize-package-bin v6.0.0 enumerates numeric keys before
// resolving basename collisions. The cleaned object is enumerated again.
#[test]
fn numeric_bin_keys_and_manifest_field_order_survive_selection() {
    let mut pack = versions(&["1.0.0"]);
    pack["name"] = json!("example");
    pack["versions"]["1.0.0"] = json!({
        "name":"example",
        "bin":{"z":"z", "nested/2":"alias", "2":"raw", "10":"ten", "01":"leading"},
        "version":"1.0.0",
        "description":"after bin"
    });
    let picked = pick_manifest(&pack, "*", &Options::default()).unwrap();
    let expected = json!({
        "name":"example",
        "bin":{"2":"alias","10":"ten","z":"z","01":"leading"},
        "version":"1.0.0",
        "description":"after bin"
    });
    assert_eq!(picked.to_string(), expected.to_string());
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
const pick = require('node:module').createRequire(process.argv[1])('npm-pick-manifest')
const assert = require('node:assert/strict')
const [pack, expected] = JSON.parse(process.argv[2])
assert.equal(JSON.stringify(pick(pack, '*')), JSON.stringify(expected))
"#;
        let status = std::process::Command::new("node")
            .arg("-e")
            .arg(script)
            .arg(oracle)
            .arg(json!([pack, picked]).to_string())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

// npm-pick-manifest v12.0.0 test/index.js,
// "accepts opts.before option to do date-based cutoffs", with JSON date coercion.
#[test]
fn non_string_publication_dates_follow_date_parse() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["dist-tags"] = json!({"latest":"1.1.0"});
    let opts = Options {
        before: timestamp("2026-03-01"),
        ..Default::default()
    };
    for date in [
        json!(true),
        json!({}),
        json!([]),
        json!(1_718_820_000_000_i64),
    ] {
        p["time"] = json!({"1.1.0":date});
        for o in [&Options::default(), &opts] {
            assert_eq!(version(&p, "latest", o), "1.0.0");
            assert_eq!(pick_manifest(&p, "1.1.0", o).unwrap_err().code, "ETARGET");
        }
    }
    for (date, expected) in [("2026-03-01", "1.1.0"), ("2026-03-02", "1.0.0")] {
        p["time"] = json!({"1.1.0":[date]});
        assert_eq!(version(&p, "*", &opts), expected);
    }
}

// npm/npm-pick-manifest 32e5062c test/index.js "accepts opts.before
// option to do date-based cutoffs". isBefore uses Date.parse.
#[test]
fn space_separated_release_times_accept_utc_and_gmt() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    for (date, utc) in [
        ("2024-10-01 GMT", "2024-10-01"),
        (" 2024-10-01    GMT ", "2024-10-01"),
        (
            "2024-10-01  8:03:04.123  Pm  PST   ",
            "2024-10-02T04:03:04.123Z",
        ),
        (
            "2024-10-01\t08:03:04.123\tPm\tPST",
            "2024-10-02T04:03:04.123Z",
        ),
        ("2024-10-01 Z", "2024-10-01"),
        ("2024-10-01 ut", "2024-10-01"),
        ("2024-10-01 00:00 EDT", "2024-10-01T04:00:00Z"),
        ("2024-10-01 est", "2024-10-01T05:00:00Z"),
        ("2024-10-01 CDT", "2024-10-01T05:00:00Z"),
        ("2024-10-01 CST", "2024-10-01T06:00:00Z"),
        ("2024-10-01 MDT", "2024-10-01T06:00:00Z"),
        ("2024-10-01 MST", "2024-10-01T07:00:00Z"),
        ("2024-10-01 PDT", "2024-10-01T07:00:00Z"),
        ("2024-10-01 20:23 PST", "2024-10-02T04:23:00Z"),
        ("2024-10-01 11:23 utc", "2024-10-01T11:23:00Z"),
        ("2024-10-01 7:30 GMT", "2024-10-01T07:30:00Z"),
        ("2024-10-01 12:11 AM PM GMT", "2024-10-01T12:11:00Z"),
        ("2024-10-01 1:11 PM AM GMT", "2024-10-01T01:11:00Z"),
        ("2024-10-01 1:2:3 UTC", "2024-10-01T01:02:03Z"),
        ("2024-10-01 1:2:003 UTC", "2024-10-01T01:02:03Z"),
        ("2024-10-01 1:02: UTC", "2024-10-01T01:02:00Z"),
        ("2024-10-01 1:02:3 PM UTC", "2024-10-01T13:02:03Z"),
        ("2024-10-01 1:2:3 +05:30", "2024-09-30T19:32:03Z"),
        ("2024-10-01 1:2:3.45 PST", "2024-10-01T09:02:03.450Z"),
        ("2024-10-01 12:00 am GMT", "2024-10-01"),
        ("2024-10-01 12:00 pm GMT", "2024-10-01T12:00:00Z"),
        ("2024-10-01 8:03:04.123 Pm PST", "2024-10-02T04:03:04.123Z"),
        ("2024-10-01 1:2 AM +09:00", "2024-09-30T16:02:00Z"),
        ("2024-10-01 1:02 pm -09:30", "2024-10-01T22:32:00Z"),
        ("2024-10-01 11:23:00.010 GMT", "2024-10-01T11:23:00.010Z"),
        ("2024-10-01 24:00:00 UTC", "2024-10-02"),
        ("2024-10-01 11:23 Z", "2024-10-01T11:23:00Z"),
        ("2024-10-01 11:23:00 +0900", "2024-10-01T02:23:00Z"),
        ("2024-10-01 11:23 UTC+0900", "2024-10-01T02:23:00Z"),
        ("2024-10-01 11:23 -08:00", "2024-10-01T19:23:00Z"),
        ("2024-10-01 GMT+0900", "2024-09-30T15:00:00Z"),
        ("2024-10-01 11:23 GMT-08:00", "2024-10-01T19:23:00Z"),
        ("2024-10-01 GMT+9", "2024-09-30T15:00:00Z"),
        ("2024-10-01 UTC+930", "2024-09-30T14:30:00Z"),
        ("2024-10-01 08:00 -05", "2024-10-01T13:00:00Z"),
        ("2024-10-01 08:00 -9:30", "2024-10-01T17:30:00Z"),
        ("2024-10-01 08:00 +5:3", "2024-10-01T02:57:00Z"),
    ] {
        p["time"] = json!({"1.1.0":date});
        let cutoff = timestamp(utc).unwrap();
        let mut opts = Options {
            before: Some(cutoff),
            ..Default::default()
        };
        assert_eq!(version(&p, "*", &opts), "1.1.0", "{date}");
        opts.before = Some(cutoff - 1);
        assert_eq!(version(&p, "*", &opts), "1.0.0", "{date}");
    }
    for date in [
        "2024-10-01T11:23 GMT",
        "2024-10-01T11:23 PST",
        "2024-10-01T08:00+9",
        "2024-10-01 -05",
        "2024-10-01 JST",
        "2024-10-01 12:00AM UTC",
        "2024-10-01 13:00 PM UTC",
        "2024-10-01 13:00 XZ UTC",
        "2024-10-01 1:2:60 UTC",
        "2024-10-01 12:11 PM X GMT",
        " 2024-10-01T00:00Z ",
        "2024-10-01 1:2:3. PST",
        "2024-10-01 +0900",
    ] {
        p["time"] = json!({"1.1.0":date});
        assert_eq!(version(&p, "*", &Options::default()), "1.0.0");
    }
}

// npm/npm-pick-manifest 32e5062c test/index.js "accepts opts.before
// option to do date-based cutoffs" and lib/index.js message interpolation.
#[test]
fn numeric_dates_and_policy_messages_use_ecmascript_number_strings() {
    let mut p = versions(&["1.0.0", "1.1.0"]);
    p["name"] = json!("demo");
    let cutoff = timestamp("2024-01-01").unwrap();
    for date in [json!(2024.0), json!([2024.0])] {
        p["time"] = json!({"1.1.0":date});
        let mut opts = Options {
            before: Some(cutoff),
            ..Default::default()
        };
        assert_eq!(version(&p, "*", &opts), "1.1.0");
        opts.before = Some(cutoff - 1);
        assert_eq!(version(&p, "*", &opts), "1.0.0");
    }
    p["policyRestrictions"] = json!({
        "versions":{"1.0.0":{"version":"1.0.0"}},
        "message":[-0.0,1e-7,1e21,9007199254740993_u64]
    });
    let err = pick_manifest(&p, "1.0.0", &Options::default()).unwrap_err();
    assert_eq!(err.code, "E403");
    assert!(err.message.ends_with("\n0,1e-7,1e+21,9007199254740992"));
}
