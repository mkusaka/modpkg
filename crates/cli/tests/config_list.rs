//! npm/cli test/lib/commands/config.js and its pinned tap snapshots.
//! Replace machine-specific paths, runtime versions and terminal settings
//! using the same placeholders as the upstream config snapshot cleaner.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn snapshot() -> Value {
    serde_json::from_str(include_str!("fixtures/config-list.json")).unwrap()
}

fn list(option: Option<&str>) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for dir in ["prefix", "global/etc", "home"] {
        fs::create_dir_all(d.join(dir)).unwrap();
    }
    fs::write(d.join("prefix/.npmrc"), "tag=from-project").unwrap();
    fs::write(d.join("global/etc/npmrc"), "init-license=from-global").unwrap();
    let user = if option.is_none() {
        "init-author-name=from-user\n_auth=bad\n//nerfdart:_auth=bad"
    } else {
        "init-author-name=from-user"
    };
    fs::write(d.join("home/.npmrc"), user).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy().to_ascii_lowercase();
        if k.starts_with("npm_config_")
            || matches!(
                k.as_str(),
                "http_proxy"
                    | "https_proxy"
                    | "proxy"
                    | "no_proxy"
                    | "node_env"
                    | "no_color"
                    | "appdata"
                    | "localappdata"
                    | "xdg_cache_home"
            )
        {
            cmd.env_remove(key);
        }
    }
    let output = cmd
        .current_dir(d.join("prefix"))
        .env("HOME", d.join("home"))
        .env("USERPROFILE", d.join("home"))
        .env("PREFIX", d.join("global"))
        .env("LC_ALL", "C")
        .env("EDITOR", "my-editor")
        .args(["config", "list", "--no-color", "--cache"])
        .arg(d.join("cache"))
        .args(option)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let raw = String::from_utf8(output.stdout).unwrap();
    let mut text = raw
        .replace("\r\n", "\n")
        .replace("\\\\", "/")
        .replace('\\', "/");
    let normal = |p: &Path| p.to_string_lossy().replace('\\', "/");
    for path in [d.canonicalize().unwrap(), d.to_owned()] {
        text = text.replace(&normal(&path), "{CWD}");
    }
    text.replace("{CWD}/cache", "{CACHE}")
        .replace("{CWD}/home/.npm\"", "{CACHE}\"")
}
fn normalize(value: &mut Value) {
    for (k, placeholder) in [
        ("viewer", "VIEWER"),
        ("shell", "SHELL"),
        ("editor", "EDITOR"),
        ("npm-version", "NPM-VERSION"),
        ("color", "COLOR"),
        ("progress", "PROGRESS"),
    ] {
        let v = value.get_mut(k).unwrap();
        if matches!(k, "progress" | "color") {
            assert!(v.is_boolean());
        } else {
            assert!(v.as_str().is_some_and(|s| !s.is_empty()));
        }
        *v = format!("{{{placeholder}}}").into();
    }
    let gyp = value.get_mut("node-gyp").unwrap();
    // Standalone Node distributions may omit the bundled node-gyp.
    assert!(
        gyp.as_str()
            .is_some_and(|s| s.is_empty() || s.ends_with("/node-gyp.js"))
    );
    *gyp = "{CWD}/node_modules/node-gyp/bin/node-gyp.js".into();
}
#[test]
fn json() {
    let mut actual: Value = serde_json::from_str(&list(Some("--json"))).unwrap();
    assert_eq!(actual["npm-version"], "12.2.3");
    normalize(&mut actual);
    assert_eq!(actual, snapshot()["json"]);
}
fn lines(text: &str) -> Vec<String> {
    text.trim_end()
        .lines()
        .map(|line| {
            if let Some((k, v)) = line.split_once(" = ") {
                let name = k.trim_start_matches("; ");
                let new = match name {
                    "node bin location" | "node version" | "npm version" | "npm-version"
                    | "editor" | "shell" | "viewer" | "color" | "progress" => {
                        assert!(!v.is_empty());
                        let label = format!("{{{}}}", name.to_uppercase().replace(' ', "-"));
                        if matches!(name, "npm-version" | "viewer" | "editor" | "shell") {
                            format!("\"{label}\"")
                        } else {
                            label
                        }
                    }
                    "node-gyp" => "\"{CWD}/node_modules/node-gyp/bin/node-gyp.js\"".to_owned(),
                    "cache" => {
                        if k.starts_with(';') {
                            "\"{CACHE}\" ; overridden by cli".into()
                        } else {
                            "\"{CACHE}\"".into()
                        }
                    }
                    _ => return line.to_string(),
                };
                format!("{k} = {new}")
            } else {
                line.to_string()
            }
        })
        .collect()
}
#[test]
fn short() {
    assert_eq!(serde_json::json!(lines(&list(None))), snapshot()["short"]);
}
#[test]
fn long() {
    assert_eq!(
        serde_json::json!(lines(&list(Some("--long")))),
        snapshot()["long"]
    );
}
