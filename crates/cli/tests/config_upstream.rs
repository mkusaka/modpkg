//! npm/cli test/lib/commands/config.js with isolated home, prefix and project.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for folder in ["project", "home", "global/etc"] {
        fs::create_dir_all(t.path().join(folder)).unwrap();
    }
    t
}
fn cmd(d: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_lowercase();
        if name.starts_with("npm_config_")
            || matches!(
                name.as_str(),
                "http_proxy" | "https_proxy" | "proxy" | "no_proxy"
            )
        {
            c.env_remove(key);
        }
    }
    c.current_dir(d.join("project"))
        .env("HOME", d.join("home"))
        .env("USERPROFILE", d.join("home"))
        .env("PREFIX", d.join("global"));
    c
}
fn invoke(c: &mut Command, ok: bool) -> (String, String) {
    let o = c.output().unwrap();
    assert_eq!(o.status.success(), ok, "{o:?}");
    (
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}
fn config(d: &Path, args: &[&str], ok: bool) -> (String, String) {
    invoke(cmd(d).arg("config").args(args), ok)
}
#[test]
fn usage() {
    let t = fixture();
    let d = t.path();
    for args in [vec![], vec!["delete"], vec!["set"]] {
        assert!(config(d, &args, false).1.contains("EUSAGE"));
    }
    assert!(
        config(d, &["--workspaces"], false)
            .1
            .contains("ENOWORKSPACES")
    );
    assert!(
        config(d, &["set", "nonexistentconfigoption", "something"], false)
            .1
            .contains("not a valid npm option")
    );
    assert!(config(d, &["set", "access=foo"], true).1.contains(&format!(
        "invalid config access=\"foo\" set in {}",
        d.join("home").join(".npmrc").display()
    )));
}
#[test]
fn user_changes() {
    let t = fixture();
    let d = t.path();
    let path = d.join("home/.npmrc");
    fs::write(&path, "access=public\nall=true\naudit=false").unwrap();
    config(d, &["delete", "access", "all"], true);
    assert_eq!(
        config(d, &["get", "access", "all"], true).0,
        "access=null\nall=false\n"
    );
    assert_eq!(fs::read_to_string(&path).unwrap().trim(), "audit=false");
    fs::write(&path, "access=public").unwrap();
    config(d, &["set", "access"], true);
    assert_eq!(config(d, &["get", "access"], true).0, "null\n");
    assert!(!path.exists());
}
#[test]
fn global_changes() {
    let t = fixture();
    let d = t.path();
    let file = d.join("global/etc/npmrc");
    fs::write(&file, "access=public\nall=true").unwrap();
    config(d, &["set", "access=restricted", "--location=global"], true);
    assert_eq!(
        config(d, &["get", "access", "--global"], true).0,
        "restricted\n"
    );
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("access=restricted")
    );
    config(d, &["delete", "access", "--global"], true);
    assert_eq!(config(d, &["get", "access", "--global"], true).0, "null\n");
    assert_eq!(fs::read_to_string(&file).unwrap().trim(), "all=true");
}
#[test]
fn protected_keys() {
    let t = fixture();
    for (key, field) in [
        ("_authToken", "_authToken"),
        ("authToken", "authToken"),
        ("//localhost:8080/:_password", "_password"),
    ] {
        let (out, err) = config(t.path(), &["get", key], false);
        assert!(
            out.is_empty() && err.contains(&format!("{field} option is protected")),
            "{err}"
        );
    }
}
#[test]
fn layers() {
    let t = fixture();
    let d = t.path();
    fs::write(d.join("project/.npmrc"), "tag=from-project").unwrap();
    fs::write(d.join("global/etc/npmrc"), "init-license=from-global").unwrap();
    fs::write(
        d.join("home/.npmrc"),
        "init-author-name=from-user\n_auth=hidden-example\n//nerfdart:_auth=hidden-example",
    )
    .unwrap();
    let short = config(d, &["list"], true).0;
    assert_eq!(short, config(d, &["get"], true).0);
    for text in [short, config(d, &["list", "--long"], true).0] {
        assert!(!text.contains("hidden-example"));
        for option in [
            "tag = \"from-project\"",
            "init-license = \"from-global\"",
            "init-author-name = \"from-user\"",
        ] {
            assert!(text.contains(option), "{text}");
        }
    }
    let public: Value = serde_json::from_str(&config(d, &["list", "--json"], true).0).unwrap();
    assert_eq!(public["tag"], "from-project");
    assert_eq!(public["init-license"], "from-global");
    assert_eq!(public["init-author-name"], "from-user");
    assert!(!public.to_string().contains("hidden-example"));
}
#[test]
fn proxy_environment() {
    let t = fixture();
    let d = t.path();
    fs::write(d.join("project/.npmrc"), "tag=value").unwrap();
    let mut command = cmd(d);
    command
        .args(["config", "list"])
        .env("HTTP_PROXY", "http://proxy.example.com:8080")
        .env("HTTPS_PROXY", "https://secure-proxy.example.com:8443")
        .env("NO_PROXY", "localhost,127.0.0.1");
    let text = invoke(&mut command, true).0;
    for part in [
        "HTTP_PROXY = \"http://proxy.example.com:8080\"",
        "HTTPS_PROXY = \"https://secure-proxy.example.com:8443\"",
        "NO_PROXY = \"localhost,127.0.0.1\"",
        "environment-related config",
    ] {
        assert!(text.contains(part), "{text}");
    }
    let (out, err) = invoke(
        command.env(
            "HTTPS_PROXY",
            "https://user:private-example@proxy.example.com/",
        ),
        true,
    );
    assert!(!out.contains("private-example") && !err.contains("private-example"));
}
#[test]
fn publish_config() {
    let t = fixture();
    let d = t.path();
    fs::write(d.join("project/package.json"),json!({"publishConfig":{"other":"not defined","registry":"https://some.registry","//some.registry:_authToken":"private-example"}}).to_string()).unwrap();
    let (out, err) = config(d, &["list"], true);
    assert!(out.contains("registry = \"https://some.registry\""));
    assert!(
        out.contains("//some.registry:_authToken = (protected)")
            && out.contains("other = \"not defined\"")
    );
    assert!(err.contains("Unknown publishConfig config \"other\""));
    assert!(!out.contains("private-example") && !err.contains("private-example"));
    let (out, err) = config(d, &["list", "--global"], true);
    assert!(
        !out.contains("https://some.registry")
            && !out.contains("publishConfig")
            && !err.contains("private-example")
    );
}
#[test]
fn fix_no_problems() {
    let t = fixture();
    let d = t.path();
    fs::write(d.join("home/.npmrc"), "").unwrap();
    assert!(config(d, &["fix"], true).0.is_empty());
}
#[test]
fn completion() {
    let t = fixture();
    let d = t.path();
    let comp = |words: &[&str], partial: &str| {
        invoke(
            cmd(d)
                .env("COMP_CWORD", (1 + words.len()).to_string())
                .args(["completion", "--", "mod"])
                .args(words)
                .arg(partial),
            true,
        )
        .0
    };
    assert_eq!(
        comp(&["config"], ""),
        "get\nset\ndelete\nls\nrm\nedit\nfix\nlist\n"
    );
    assert_eq!(comp(&["config"], "l"), "ls\n");
    // Object.keys(require('@npmcli/config/lib/definitions').definitions)
    // from npm 12.2.3. The pinned declaration order is observable in shells.
    let all = include_str!("fixtures/config-completion.txt").replace("\r\n", "\n");
    for sub in ["get", "set", "delete", "rm"] {
        assert_eq!(comp(&["config", sub], ""), all);
    }
    assert_eq!(comp(&["get"], ""), all);
    assert_eq!(comp(&["config", "set", "foo"], ""), "");
    for sub in ["edit", "fix", "list", "ls"] {
        assert_eq!(comp(&["config", sub], ""), "");
    }
}
#[cfg(unix)]
#[test]
fn edit() {
    use std::os::unix::fs::PermissionsExt;
    let t = fixture();
    let d = t.path();
    let file = d.join("home/.npmrc");
    let editor = d.join("editor");
    fs::write(&file, "foo=bar\nbar=baz").unwrap();
    fs::write(
        &editor,
        "#!/bin/sh\n[ \"$#\" = 1 ] || exit 2\nprintf %s \"$1\" > editor-arg\n",
    )
    .unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
    let flag = format!("--editor={}", editor.display());
    config(d, &["edit", &flag], true);
    assert_eq!(
        fs::read_to_string(d.join("project/editor-arg")).unwrap(),
        file.to_string_lossy()
    );
    let contents = fs::read_to_string(&file).unwrap();
    assert!(
        contents.contains("foo=bar")
            && contents.contains("bar=baz")
            && contents.contains("shown below with default values")
    );
    fs::write(
        &editor,
        "#!/bin/sh\nprintf %s \"$1\" > editor-arg2\nexit 1\n",
    )
    .unwrap();
    let (_, err) = config(d, &["edit", &flag], false);
    assert!(err.contains("editor process exited with code: 1"));
    assert_eq!(
        fs::read_to_string(d.join("project/editor-arg2")).unwrap(),
        file.to_string_lossy()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), contents);
}

#[test]
fn keyless_get_and_explicit_json_listing_use_different_formats() {
    let t = fixture();
    let root = t.path();
    let text = config(root, &["get", "--json"], true).0;
    assert!(text.contains("; \"cli\" config from command line options\n\njson = true\n"));
    let report = |args: &[&str]| {
        let output = config(root, args, true).0;
        serde_json::from_str::<Value>(&output).unwrap()
    };
    let full = report(&["list", "--json"]);
    assert_eq!(full["json"], true);
    assert_eq!(report(&["ls", "ignored", "--json"]), full);
}
