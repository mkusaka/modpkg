//! Ported from npm/cli test/lib/utils/reify-output.js (ISC).
#[path = "../src/utils/reify_output.rs"]
mod output;
use serde_json::{Value, json};
use std::{fs, process::Command};

fn run(pkgs: usize, args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut deps = json!({});
    for i in 0..pkgs {
        let name = format!("pkg{i}");
        let path = root.join(&name);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("package.json"),json!({"name":name,"version":"1.0.0","funding":{"type":"foo","url":format!("https://example.com/{i}")}}).to_string()).unwrap();
        deps[&name] = format!("file:{name}").into();
    }
    fs::write(
        root.join("package.json"),
        json!({"name":"foo","version":"1.0.0","dependencies":deps}).to_string(),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--ignore-scripts",
            "--no-audit",
            "--offline",
            "--fund",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn missing_funding() {
    assert!(!run(0, &[]).contains("looking for funding"));
    assert_eq!(output::funding(0, false), None);
}
#[test]
fn single_funding() {
    assert!(run(1, &[]).contains("1 package is looking for funding"));
}
#[test]
fn many_funding() {
    assert!(run(3, &[]).contains("3 packages are looking for funding"));
}
#[test]
fn disabled_funding() {
    assert!(!run(1, &["--no-fund"]).contains("looking for funding"));
}
#[test]
fn global_funding() {
    assert_eq!(output::funding(1, true), None);
}
#[test]
fn silent() {
    for flags in [
        &["--silent"][..],
        &["--silent", "--json"],
        &["--silent", "--dry-run"],
    ] {
        assert_eq!(run(1, flags), "");
    }
}
#[test]
fn diff_output() {
    for flag in ["--dry-run", "--long"] {
        let text = run(1, &[flag]);
        assert!(text.contains("add pkg0 1.0.0"), "{text}");
        let result: Value = serde_json::from_str(&run(1, &[flag, "--json"])).unwrap();
        assert_eq!(result["added"], 1);
    }
}
#[test]
fn change_summary() {
    assert_eq!(output::summary(0, 0, 0, 0, 10), "\nup to date in 10ms");
    assert_eq!(
        output::summary(0, 0, 0, 3, 1500),
        "\nup to date, audited 3 packages in 2s"
    );
    assert_eq!(
        output::summary(1, 2, 1, 4, 60400),
        "\nadded 1 package, removed 2 packages, changed 1 package, and audited 4 packages in 1m"
    );
}
fn blocked() -> [Value; 2] {
    [
        json!({"name":"canvas","version":"2.11.0","scripts":{"install":"node-gyp rebuild"}}),
        json!({"name":"sharp","version":"0.33.2","scripts":{"preinstall":"pre","postinstall":"post"}}),
    ]
}
#[test]
fn scripts() {
    let text = output::warning(&blocked(), false).unwrap();
    for part in [
        "2 packages had install scripts blocked because they are not covered by allowScripts",
        "canvas@2.11.0 (install: node-gyp rebuild)",
        "sharp@0.33.2 (preinstall: pre; postinstall: post)",
        "mod install-scripts ls",
    ] {
        assert!(text.contains(part), "{text}");
    }
}
#[test]
fn global_scripts() {
    let text = output::warning(&blocked(), true).unwrap();
    for part in [
        "2 packages had install scripts blocked",
        "canvas@2.11.0 (install: node-gyp rebuild)",
        "mod install -g --allow-scripts=canvas,sharp",
        "mod config set allow-scripts=canvas,sharp",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!text.contains("approve-scripts"));
}
#[test]
fn single_script() {
    let text = output::warning(
        &[json!({"name":"one","version":"1.0.0","scripts":{"install":"do"}})],
        false,
    )
    .unwrap();
    assert!(text.contains("1 package had install scripts blocked"));
}
#[test]
fn optional_script() {
    let text=output::warning(&[json!({"name":"opt","version":"1.0.0","optional":true,"devOptional":true,"scripts":{"install":"cmd"}})],false).unwrap();
    assert!(text.contains("1 package had install scripts blocked"));
    assert!(text.contains("opt@1.0.0 (install: cmd)"));
}
#[test]
fn fallback_name() {
    let text = output::warning(
        &[json!({"name":"fallback","scripts":{"install":"cmd"}})],
        false,
    )
    .unwrap();
    assert!(text.contains(" fallback (install: cmd)"));
}
#[test]
fn json_scripts() {
    let mut report = json!({});
    let root = std::env::current_dir().unwrap();
    output::include_scripts(&mut report, &[], &root);
    assert!(report.get("unreviewedScripts").is_none());
    let pkg =
        json!({"name":"pkg","version":"1.0.0","path":root.join("x"),"scripts":{"install":"cmd"}});
    let fallback = json!({"name":"fallback","path":"x","scripts":{"install":"cmd"}});
    output::include_scripts(&mut report, &[pkg.clone(), fallback], &root);
    assert_eq!(report["unreviewedScripts"][0], pkg);
    assert_eq!(report["unreviewedScripts"][1]["name"], "fallback");
    assert_eq!(
        report["unreviewedScripts"][1]["path"],
        json!(root.join("x"))
    );
}

#[test]
fn packages_changed_snapshots() {
    // Extracted from npm/cli tap-snapshots/test/lib/utils/reify-output.js.test.cjs.
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/reify-output.json")).unwrap();
    assert_eq!(cases.len(), 164);
    for case in cases {
        let count = |key: &str| case[key].as_u64().unwrap() as usize;
        let (a, r, c, v) = (
            count("added"),
            count("removed"),
            count("changed"),
            count("audited"),
        );
        let audit = (v > 0).then(|| {
            let metadata = json!({"vulnerabilities":{"total":0}});
            if case["command"] == "audit" {
                json!({"vulnerabilities":{},"metadata":metadata})
            } else {
                metadata
            }
        });
        let actual = if case["json"] == true {
            let entry = |i: usize, dir: &str, minor: usize| json!({"path":format!("test/{dir}{i}"),"name":format!("@npmcli/pkg{i}"),"version":format!("1.{minor}.{i}")});
            let nodes = |n: usize| (0..n).map(|i| entry(i, "", 0)).collect();
            let changes = (0..c)
                .map(|i| json!({"from":entry(i,"a/",0),"to":entry(i,"i/",1)}))
                .collect();
            output::json_summary(nodes(a), nodes(r), changes, v, 0, audit)
        } else {
            let mut text = output::summary(a, r, c, v, 42).replace("42ms", "{TIME}");
            if let Some(line) = audit.as_ref().and_then(output::vulnerability_count) {
                text.push('\n');
                text.push_str(&line);
            }
            text.into()
        };
        assert_eq!(actual, case["expected"], "{case}");
    }
}
