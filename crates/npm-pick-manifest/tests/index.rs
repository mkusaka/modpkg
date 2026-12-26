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
#[test]
fn policy_restrictions() {
    let d = Options::default();
    let mut p = versions(&["1.0.0", "2.0.0", "2.0.5"]);
    p["dist-tags"] = json!({"latest":"2.1.0"});
    p["policyRestrictions"] = versions(&["2.1.0"]);
    for w in ["2", "", "1 || 2"] {
        assert_eq!(version(&p, w, &d), "2.0.5");
    }
    assert_eq!(pick_manifest(&p, "2.1.0", &d).unwrap_err().code, "E403");
    p["policyRestrictions"] = versions(&["2.1.0", "2.1.5"]);
    assert_eq!(pick_manifest(&p, "2.1", &d).unwrap_err().code, "E403");
    p["versions"].as_object_mut().unwrap().shift_remove("1.0.0");
    p["dist-tags"] = json!({"latest":"2.0.5","borked":"2.1.5"});
    p["policyRestrictions"] = versions(&["1.0.0", "2.1.0", "2.1.5"]);
    for w in ["1", "borked"] {
        assert_eq!(pick_manifest(&p, w, &d).unwrap_err().code, "E403");
    }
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
