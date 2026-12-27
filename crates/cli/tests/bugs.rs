//! npm/cli test/lib/commands/bugs.js. Use cached manifests and suppress browser launches.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    let output = cmd
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_registry", "https://registry.invalid/")
        .env("npm_config_offline", "true")
        .arg("bugs")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn seed(root: &Path, name: &str, mut pkg: Value) {
    let version = match name {
        "mailtest" => "3.7.4",
        "secondmailtest" => "0.1.1",
        _ => "1.2.3",
    };
    pkg["name"] = name.into();
    pkg["version"] = version.into();
    let packument = json!({
        "name":name,"versions":{(version):pkg},"dist-tags":{"latest":version}
    });
    let bytes = serde_json::to_vec(&packument).unwrap();
    let path = root.join("cache/_cacache");
    let url = format!("https://registry.invalid/{name}");
    let sri = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
    let digest = modpkg_ssri::Integrity::parse(&sri.to_string()).unwrap();
    modpkg_cacache::write(&path, &digest, &bytes).unwrap();
    modpkg_cacache::entry_index::record(&path, &url, &digest, bytes.len()).unwrap();
}

#[test]
fn usage() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(run(tmp.path(), &["--help"]).contains("mod bugs"));
}

#[test]
fn open_bugs_urls_and_emails() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = "https://example.com";
    let project = json!({"name":"thispkg","version":"1.2.3","bugs":home});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    seed(root, "nobugs", json!({}));
    seed(root, "nullbugs", json!({"bugs":null}));
    seed(root, "bugsobj-nourl", json!({"bugs":{"no":"url here"}}));
    let string = "https://bugzilla.localhost/bugsurl";
    let object = "https://bugzilla.localhost/bugsobj";
    seed(root, "bugsurl", json!({"bugs":string}));
    seed(root, "bugsobj", json!({"bugs":{"url":object}}));
    let repo = "https://github.com/foo/repourl";
    seed(root, "repourl", json!({"repository":repo}));
    let repo = "https://github.com/foo/repoobj";
    seed(root, "repoobj", json!({"repository":{"url":repo}}));
    let mail = json!({"bugs":{"email":"hello@example.com"}});
    seed(root, "mailtest", mail);
    let mail = json!({"bugs":{"email":"ABC432abc@a.b.example.net"}});
    seed(root, "secondmailtest", mail);
    let fallback = "https://www.npmjs.com/package/bugsobj-nourl";
    for (pkg, expected) in [
        (".", home),
        ("nobugs", "https://www.npmjs.com/package/nobugs"),
        ("nullbugs", "https://www.npmjs.com/package/nullbugs"),
        ("bugsobj-nourl", fallback),
        ("bugsurl", string),
        ("bugsobj", object),
        ("repourl", "https://github.com/foo/repourl/issues"),
        ("repoobj", "https://github.com/foo/repoobj/issues"),
        ("mailtest", "mailto:hello@example.com"),
        ("secondmailtest", "mailto:ABC432abc@a.b.example.net"),
    ] {
        let out = run(root, &["--json", "--no-browser", "--offline", pkg]);
        let result: Value = serde_json::from_str(&out).unwrap();
        let name = if pkg == "." { "thispkg" } else { pkg };
        let title = format!("{name} bugs available at the following URL");
        assert_eq!(result, json!({"title":title,"url":expected}), "{pkg}");
    }
    let out = run(root, &["--json", "--no-browser", "--offline"]);
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["url"], home);
}

#[test]
fn empty_email_falls_back_to_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = json!({"name":"host","bugs":{"email":""},"repository":"github:foo/host"});
    fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    let out = run(tmp.path(), &["--json", "--no-browser", "--offline"]);
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["url"], "https://github.com/foo/host/issues");
}
