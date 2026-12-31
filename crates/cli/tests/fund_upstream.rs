//! Port of npm/cli test/lib/commands/fund.js. No web browser or public registry.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};
const PICK: &str = "Run `npm fund [<package-spec>] --which=1`, for example, to open the first funding URL listed in that package";
fn write(dir: &Path, location: &str, name: &str, mut data: Value) {
    let path = dir.join(location);
    fs::create_dir_all(&path).unwrap();
    data["name"] = name.into();
    if !data["version"].is_string() {
        data["version"] = "1.0.0".into();
    }
    fs::write(path.join("package.json"), data.to_string()).unwrap();
}
fn cmd(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .env_remove("npm_config_browser")
        .env_remove("NPM_CONFIG_BROWSER");
    cmd
}
fn run(dir: &Path, args: &[&str], ok: bool) -> String {
    let o = cmd(dir)
        .args(["fund", "--no-unicode", "--no-color", "--fetch-retries=0"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(o.status.success(), ok, "{o:?}");
    String::from_utf8(if ok { o.stdout } else { o.stderr })
        .unwrap()
        .trim()
        .into()
}
fn report(dir: &Path) -> Value {
    serde_json::from_str(&run(dir, &["--json", "--offline"], true)).unwrap()
}
fn link(target: &str, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target.replace('/', "\\"), path).unwrap();
}

#[test]
fn completion() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(d, "", "project", json!({}));
    write(d, "node_modules/foo", "foo", json!({}));
    let o = cmd(d)
        .env_remove("NPM_CONFIG_PREFIX")
        .env("npm_config_prefix", d.join("global"))
        .env_remove("PREFIX")
        .env("COMP_CWORD", "2")
        .args(["completion", "--", "mod", "fund", ""])
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
    assert_eq!(o.stdout, b"foo\n");
}
#[test]
fn empty_and_global() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(d, "", "no-funding-package", json!({"version":"0.0.0"}));
    assert_eq!(run(d, &[], true), "no-funding-package@0.0.0");
    assert!(
        run(d, &["--global"], false)
            .contains("EFUNDGLOBAL: `npm fund` does not support global packages")
    );
    assert!(run(d, &["--which=0"], false).contains("must be given a positive integer"));
}
fn maintainer(d: &Path) {
    let funding = json!({"type":"individual","url":"http://example.com/donate"});
    write(
        d,
        "",
        "maintainer-owns-all-deps",
        json!({"funding":funding,"dependencies":{"dep-foo":"*","dep-bar":"*"}}),
    );
    write(
        d,
        "node_modules/dep-foo",
        "dep-foo",
        json!({"funding":funding,"dependencies":{"dep-sub-foo":"*"}}),
    );
    write(
        d,
        "node_modules/dep-foo/node_modules/dep-sub-foo",
        "dep-sub-foo",
        json!({"funding":funding}),
    );
    write(
        d,
        "node_modules/dep-bar",
        "dep-bar",
        json!({"funding":funding}),
    );
}
#[test]
fn same_maintainer() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    maintainer(d);
    let funding = json!({"type":"individual","url":"http://example.com/donate"});
    assert_eq!(
        run(d, &[], true),
        "http://example.com/donate\n  `-- maintainer-owns-all-deps@1.0.0, dep-foo@1.0.0, dep-sub-foo@1.0.0, dep-bar@1.0.0"
    );
    assert_eq!(
        report(d),
        json!({"length":3,"name":"maintainer-owns-all-deps","version":"1.0.0","funding":funding,"dependencies":{
            "dep-foo":{"version":"1.0.0","funding":funding,"dependencies":{"dep-sub-foo":{"version":"1.0.0","funding":funding}}},
            "dep-bar":{"version":"1.0.0","funding":funding}
        }})
    );
}
#[test]
fn nested() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(
        d,
        "",
        "nested-no-funding-packages",
        json!({"dependencies":{"foo":"*"},"devDependencies":{"lorem":"*"}}),
    );
    write(
        d,
        "node_modules/foo",
        "foo",
        json!({"dependencies":{"bar":"*"}}),
    );
    let funding = json!({"type":"individual","url":"http://example.com/donate"});
    write(
        d,
        "node_modules/foo/node_modules/bar",
        "bar",
        json!({"funding":funding}),
    );
    write(
        d,
        "node_modules/foo/node_modules/bar/node_modules/sub-bar",
        "sub-bar",
        json!({"funding":"https://example.com/sponsor"}),
    );
    write(
        d,
        "node_modules/lorem",
        "lorem",
        json!({"funding":{"url":"https://example.com/lorem"}}),
    );
    assert_eq!(
        run(d, &[], true),
        "nested-no-funding-packages@1.0.0\n+-- https://example.com/lorem\n|   `-- lorem@1.0.0\n`-- http://example.com/donate\n    `-- bar@1.0.0"
    );
    assert_eq!(
        report(d),
        json!({"length":2,"name":"nested-no-funding-packages","version":"1.0.0","dependencies":{
            "lorem":{"version":"1.0.0","funding":{"url":"https://example.com/lorem"}},
            "bar":{"version":"1.0.0","funding":funding}
        }})
    );
    assert!(
        run(d, &["foo", "--offline"], false)
            .contains("ENOFUND: No valid funding method available for: foo")
    );
}
#[test]
fn multiple_sources() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(
        d,
        "",
        "nested-multiple-funding-packages",
        json!({"funding":["https://one.example.com","https://two.example.com"],"dependencies":{"foo":"*"},"devDependencies":{"bar":"*"}}),
    );
    write(
        d,
        "node_modules/foo",
        "foo",
        json!({"funding":["http://example.com",{"url":"http://sponsors.example.com/me"},"http://collective.example.com"]}),
    );
    write(
        d,
        "node_modules/bar",
        "bar",
        json!({"funding":["http://collective.example.com",{"url":"http://sponsors.example.com/you"}]}),
    );
    assert_eq!(
        report(d),
        json!({"length":2,"name":"nested-multiple-funding-packages","version":"1.0.0","funding":[{"url":"https://one.example.com"},{"url":"https://two.example.com"}],"dependencies":{
            "foo":{"version":"1.0.0","funding":[{"url":"http://example.com"},{"url":"http://sponsors.example.com/me"},{"url":"http://collective.example.com"}]},
            "bar":{"version":"1.0.0","funding":[{"url":"http://collective.example.com"},{"url":"http://sponsors.example.com/you"}]}
        }})
    );
    assert_eq!(
        run(d, &["."], true),
        format!(
            "1: Funding available at the following URL: https://one.example.com\n2: Funding available at the following URL: https://two.example.com\n{PICK}"
        )
    );
    assert_eq!(
        run(d, &["foo", "--which=100"], true),
        format!(
            "--which=100 is not a valid index\n1: Funding available at the following URL: http://example.com\n2: Funding available at the following URL: http://sponsors.example.com/me\n3: Funding available at the following URL: http://collective.example.com\n{PICK}"
        )
    );
}
#[test]
fn missing_version_and_typed_sources() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("package.json"),json!({"name":"foo","funding":[{"type":"Foo","url":"http://example.com/foo"},{"type":"Lorem","url":"http://example.com/foo-lorem"}]}).to_string()).unwrap();
    assert_eq!(run(d, &[], true), "http://example.com/foo\n  `-- foo");
    assert_eq!(
        run(d, &["."], true),
        format!(
            "1: Foo funding available at the following URL: http://example.com/foo\n2: Lorem funding available at the following URL: http://example.com/foo-lorem\n{PICK}"
        )
    );
}
#[test]
fn funding_json_only_buffers_a_selected_url() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(
        d,
        "",
        "foo",
        json!({"funding":["http://example.com/foo",{"type":"Lorem","url":"http://example.com/bar"}]}),
    );
    let choices = format!(
        "1: Funding available at the following URL: http://example.com/foo\n2: Lorem funding available at the following URL: http://example.com/bar\n{PICK}"
    );
    assert_eq!(run(d, &[".", "--json", "--browser=false"], true), choices);
    for index in ["--which=2", "--which=3"] {
        let args = [".", "--no-browser", index, "--json"];
        assert_eq!(run(d, &args, true), choices);
    }
    assert_eq!(
        run(d, &[".", "--browser", "false", "--which=2"], true),
        "Lorem funding available at the following URL:\nhttp://example.com/bar"
    );
    assert_eq!(
        run(d, &[".", "--json", "--browser=false", "--which=3"], true),
        format!("--which=3 is not a valid index\n{choices}")
    );
    assert_eq!(
        run(d, &[".", "--json", "--browser=false", "--which=2"], true),
        r#"{
  "title": "Lorem funding available at the following URL",
  "url": "http://example.com/bar"
}"#
    );
}

#[test]
fn colors() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(
        d,
        "",
        "test-fund-colors",
        json!({"dependencies":{"a":"^1.0.0","b":"^1.0.0","c":"^1.0.0"}}),
    );
    for name in ["a", "c", "d", "e"] {
        let link = if name == "c" { "b" } else { name };
        write(
            d,
            &format!("node_modules/{name}"),
            name,
            json!({"funding":format!("http://example.com/{link}")}),
        );
    }
    write(
        d,
        "node_modules/b",
        "b",
        json!({"funding":"http://example.com/b","dependencies":{"d":"^1.0.0","e":"^1.0.0"}}),
    );
    assert_eq!(
        run(d, &["--color=always"], true),
        "test-fund-colors@1.0.0\n+-- \x1b[34mhttp://example.com/a\x1b[39m\n|   `-- a@1.0.0\n`-- \x1b[34mhttp://example.com/b\x1b[39m\n  | `-- b@1.0.0\x1b[2m,\x1b[22m c@1.0.0\n  +-- \x1b[34mhttp://example.com/d\x1b[39m\n  |   `-- d@1.0.0\n  `-- \x1b[34mhttp://example.com/e\x1b[39m\n      `-- e@1.0.0"
    );
}
#[test]
fn workspace_filters() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(
        d,
        "",
        "workspaces-support",
        json!({"workspaces":["packages/*"],"dependencies":{"d":"^1.0.0"}}),
    );
    write(
        d,
        "node_modules/c",
        "c",
        json!({"funding":["http://example.com/c","http://example.com/c-other"]}),
    );
    write(
        d,
        "node_modules/d",
        "d",
        json!({"funding":"http://example.com/d"}),
    );
    write(
        d,
        "packages/a",
        "a",
        json!({"funding":"https://example.com/a","dependencies":{"c":"^1.0.0"}}),
    );
    write(
        d,
        "packages/b",
        "b",
        json!({"funding":"http://example.com/b","dependencies":{"d":"^1.0.0"}}),
    );
    for name in ["a", "b"] {
        link(
            &format!("../packages/{name}"),
            &d.join("node_modules").join(name),
        );
    }
    for filter in ["a", "./packages/a"] {
        assert_eq!(
            run(d, &["--workspace", filter], true),
            "workspaces-support@1.0.0\n`-- https://example.com/a\n  | `-- a@1.0.0\n  `-- http://example.com/c\n      `-- c@1.0.0"
        );
    }
}
#[test]
fn missing_registry_package() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(d, "", "project", json!({}));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(listener, vec![("404 Not Found", json!({}))]);
    assert!(
        run(d, &["foo", "--registry", &url], false)
            .contains("ENOFUND: No valid funding method available for: foo")
    );
    assert_eq!(server.join().unwrap()[0].0, "GET /foo");
}

#[cfg(unix)]
fn browser(d: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = d.join("browser fixture");
    fs::write(
        &p,
        "#!/bin/sh\n[ \"$#\" = 1 ] || exit 3\nprintf %s \"$1\" > opened\n",
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    format!("--browser={}", p.display())
}
#[cfg(unix)]
fn opened(d: &Path, args: &[&str], expected: &str) {
    let flag = browser(d);
    let mut args = args.to_vec();
    args.push(&flag);
    assert_eq!(run(d, &args, true), "");
    assert_eq!(fs::read_to_string(d.join("opened")).unwrap(), expected);
    fs::remove_file(d.join("opened")).unwrap();
}
#[cfg(unix)]
#[test]
fn root_browser() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    maintainer(d);
    opened(d, &["."], "http://example.com/donate");
    opened(d, &[".", "--json"], "http://example.com/donate");
    write(
        d,
        "",
        "foo",
        json!({"funding":"https://example.com/sponsor"}),
    );
    opened(d, &["."], "https://example.com/sponsor");
    write(
        d,
        "",
        "foo",
        json!({"funding":["https://one.example.com","https://two.example.com"]}),
    );
    opened(d, &[".", "--which=1"], "https://one.example.com");
}
#[cfg(unix)]
#[test]
fn browser_error_and_project_isolation() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(d, "", "foo", json!({"funding":"http://npmjs.org"}));
    let flag = browser(d);
    fs::write(d.join(".npmrc"), &flag[2..]).unwrap();
    assert!(run(d, &["."], true).contains("http://npmjs.org"));
    assert!(run(d, &[".", &flag, "--no-browser"], true).contains("http://npmjs.org"));
    assert!(!d.join("opened").exists());
    fs::write(
        d.join("browser fixture"),
        "#!/bin/sh\necho ERROR >&2\nexit 12\n",
    )
    .unwrap();
    let err = run(d, &[".", &flag], false);
    assert!(
        err.contains("ERROR") && err.contains("Failed to open browser"),
        "{err}"
    );
}
#[cfg(unix)]
#[test]
fn linked_and_conflicting_packages() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(d, "", "using-symlink-ref", json!({}));
    write(d, "a", "a", json!({"funding":"http://example.com/a"}));
    fs::create_dir(d.join("node_modules")).unwrap();
    link("../a", &d.join("node_modules/a"));
    opened(d, &["./node_modules/a"], "http://example.com/a");
    fs::remove_file(d.join("node_modules/a")).unwrap();
    write(
        d,
        "node_modules/a",
        "a",
        json!({"funding":"http://example.com/a"}),
    );
    write(
        d,
        "node_modules/b",
        "a",
        json!({"funding":"http://example.com/b"}),
    );
    write(
        d,
        "node_modules/b/node_modules/a",
        "a",
        json!({"version":"1.0.1","funding":"http://example.com/_AAA"}),
    );
    opened(d, &["a"], "http://example.com/_AAA");
    write(
        d,
        "",
        "conflicting-funding-packages",
        json!({"dependencies":{"foo":"1.0.0"},"devDependencies":{"bar":"1.0.0"}}),
    );
    write(
        d,
        "node_modules/foo",
        "foo",
        json!({"funding":"http://example.com/1"}),
    );
    write(
        d,
        "node_modules/bar",
        "bar",
        json!({"dependencies":{"foo":"2.0.0"}}),
    );
    write(
        d,
        "node_modules/bar/node_modules/foo",
        "foo",
        json!({"version":"2.0.0","funding":"http://example.com/2"}),
    );
    opened(d, &["foo", "--which=1"], "http://example.com/2");
}
#[cfg(unix)]
#[test]
fn registry_funding() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    write(d, "", "project", json!({}));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(
        listener,
        vec![(
            "200 OK",
            json!({"name":"ntl","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":"ntl","version":"1.0.0","funding":"http://example.com/pacote"}}}),
        )],
    );
    opened(d, &["ntl", "--registry", &url], "http://example.com/pacote");
    assert_eq!(server.join().unwrap()[0].0, "GET /ntl");
}

// npm/cli@7acc3775 fund.js urlMessage and open-url.js outputMsg buffer
// the unescaped title. display.js serializes each report exactly once.
#[test]
fn selected_json_title_preserves_quotes_and_report_uses_js_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let kind = "O'Brien \"team\"\n公益";
    let url = "https://example.com/fund";
    let funding = json!({"type":kind,"url":url});
    let pkg = json!({"name":"mint","version":42.0,"funding":funding});
    fs::write(d.join("package.json"), pkg.to_string()).unwrap();
    let output = run(d, &[".", "--json", "--no-browser"], true);
    let chosen: Value = serde_json::from_str(&output).unwrap();
    let title = format!("{kind} funding available at the following URL");
    assert_eq!(chosen, json!({"title":title,"url":url}));
    let info = report(d);
    assert_eq!(info["version"], 42);
    assert_eq!(info["funding"], funding);
}

// npm/cli@7acc3775 fund.js exec and open-url.js read config.get('json')
// after nopt binds operands, including separated false and later resets.
#[test]
fn funding_json_uses_the_effective_project_and_command_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(root, "", "app", json!({}));
    let expected = report(root);
    let value = |args: &[&str]| serde_json::from_str::<Value>(&run(root, args, true)).unwrap();
    assert_eq!(value(&["--json=true"]), expected);
    assert_eq!(value(&["--no-json", "--json"]), expected);
    fs::write(root.join(".npmrc"), "json=true\n").unwrap();
    assert_eq!(value(&[]), expected);
    for args in [["--json", "false"], ["--json", "--no-json"]] {
        assert_eq!(run(root, &args, true), "app@1.0.0");
    }
    let out = cmd(root)
        .args(["fund", ".", "--offline", "--no-browser"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOFUND");
}
