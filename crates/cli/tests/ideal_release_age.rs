//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js, release
//! age exclusions. Use the CLI to exercise config, pacote and ideal placement.
#[path = "support/registry.rs"]
mod registry;

use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Command};

const PACKAGE: &str = "@isaacs/testing-bundle-dupes-b";

fn install(name: &str, exclusions: &[&str], expected: &str) {
    let args = ["install", "--before=2021-04-23T16:24:00Z"];
    resolve(name, exclusions, expected, &args);
}

fn resolve(name: &str, exclusions: &[&str], expected: &str, args: &[&str]) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let spec = if name == PACKAGE {
        "2".to_owned()
    } else {
        format!("npm:{PACKAGE}@2")
    };
    fs::write(
        root.join("package.json"),
        json!({"dependencies":{(name):spec}}).to_string(),
    )
    .unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/", socket.local_addr().unwrap());
    let manifest = |version: &str| json!({"name":PACKAGE,"version":version,"dist":{"tarball":format!("{origin}pkg-{version}.tgz"),"shasum":"0123456789abcdef0123456789abcdef01234567"}});
    let metadata = json!({"name":PACKAGE,"dist-tags":{"latest":"2.1.0","previous":"2.0.0"},
        "versions":{"2.0.0":manifest("2.0.0"),"2.1.0":manifest("2.1.0")},
        "time":{"2.0.0":"2021-04-23T16:23:59Z","2.1.0":"2021-04-23T16:25:15Z"}});
    let server = registry::serve(socket, vec![("200 OK", metadata)]);
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(args)
        .current_dir(root)
        .env("HOME", root)
        .env("npm_config_offline", "false")
        .args([
            "--ignore-scripts",
            "--no-audit",
            "--package-lock-only",
            "--registry",
            &origin,
            "--cache",
            "cache",
        ])
        .args(exclusions.iter().flat_map(|v| {
            if exclusions.len() == 1 {
                vec![format!("--min-release-age-exclude={v}")]
            } else {
                vec!["--min-release-age-exclude".to_owned(), v.to_string()]
            }
        }))
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let requests = server.join().unwrap();
    assert!(
        requests[0]
            .0
            .eq_ignore_ascii_case("GET /@isaacs%2ftesting-bundle-dupes-b"),
        "{requests:?}"
    );
    let lock: Value =
        serde_json::from_slice(&fs::read(root.join("package-lock.json")).unwrap()).unwrap();
    let resolved = &lock["packages"][format!("node_modules/{name}")];
    assert_eq!(resolved["version"], expected);
    if name != PACKAGE {
        assert_eq!(resolved["name"], PACKAGE);
    }
    if args.contains(&"init") {
        assert!(root.join("member/package.json").is_file());
        assert_eq!(lock["packages"]["node_modules/member"]["link"], true);
    }
    assert!(!root.join("node_modules").exists());
}

#[test]
fn before_without_exclude() {
    install(PACKAGE, &[], "2.0.0");
}
#[test]
fn exclude_exact_name() {
    install(PACKAGE, &[PACKAGE], "2.1.0");
}
#[test]
fn exclude_scope_glob() {
    install(PACKAGE, &["@isaacs/*"], "2.1.0");
}
#[test]
fn nonmatching_exclusions() {
    install(PACKAGE, &["some-other-pkg", "@other/*"], "2.0.0");
}
#[test]
fn alias_does_not_bypass_cutoff() {
    install("dupes", &["dupes"], "2.0.0");
}

#[test]
fn repeated_exclusions_keep_the_first_match() {
    install(PACKAGE, &[PACKAGE, "@other/*"], "2.1.0");
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js forwards the flattened
// before date and every release-age exclusion to workspace reification.
#[test]
fn workspace_init_preserves_cutoffs_and_repeated_exclusions() {
    let args = [
        "--before",
        "2021-04-23T16:24:00Z",
        "init",
        "-y",
        "-w",
        "member",
        "--min-release-age=1",
    ];
    resolve(PACKAGE, &[], "2.0.0", &args);
    resolve(PACKAGE, &["@isaacs/*", "@other/*"], "2.1.0", &args);
}

// npm/cli 7acc3775 config definitions before and min-release-age are
// nullable. nopt retains the last scalar, including an explicit reset.
#[test]
fn release_cutoff_resets_follow_cli_order() {
    let date = "--before=2021-04-23T16:24:00Z";
    for reset in ["--no-before", "--before=false"] {
        resolve(PACKAGE, &[], "2.1.0", &["install", date, reset]);
        resolve(PACKAGE, &[], "2.0.0", &[reset, "install", date]);
    }
    let age = "--min-release-age=100000";
    for reset in ["--no-min-release-age", "--min-release-age=false"] {
        resolve(PACKAGE, &[], "2.1.0", &["install", age, reset]);
    }
}

// npm/cli 7acc3775 lib/utils/update-workspaces.js forwards the default
// tag to Arborist. Both versions satisfy the owner's major range.
#[test]
fn workspace_init_uses_the_last_matching_dist_tag() {
    let args = ["init", "-y", "-w", "member", "--tag", "previous"];
    resolve(PACKAGE, &[], "2.0.0", &args);
    let mut overridden = args.to_vec();
    overridden.push("--tag=latest");
    resolve(PACKAGE, &[], "2.1.0", &overridden);
}
