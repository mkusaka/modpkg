//! npm/cli test/lib/commands/publish.js using a disposable loopback registry.
#[path = "support/registry.rs"]
mod registry;
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::Path, process::Command};

const PKG: &str = "@npmcli/test-package";
fn package(version: &str) -> Value {
    json!({"name":PKG,"description":"npm test package","version":version})
}
fn write(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("package.json"),
        serde_json::to_string_pretty(pkg).unwrap(),
    )
    .unwrap();
}
fn invoke(dir: &Path, args: &[&str], ok: bool) -> (String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .arg("publish")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    let text = |v| String::from_utf8(v).unwrap().replace("\r\n", "\n");
    (text(out.stdout), text(out.stderr))
}
type Reply = (&'static str, Value);
struct Mock(TcpListener, String);
impl Mock {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        Self(listener, base)
    }
    fn run(
        self,
        dir: &Path,
        args: &[&str],
        replies: Vec<Reply>,
        ok: bool,
    ) -> (String, String, Vec<(String, Value)>) {
        let mut options = vec!["--registry", &self.1, "--no-unicode"];
        options.extend_from_slice(args);
        let server = registry::serve(self.0.try_clone().unwrap(), replies);
        let (output, log) = invoke(dir, &options, ok);
        let requests = server.join().unwrap();
        self.0.set_nonblocking(true).unwrap();
        assert!(self.0.accept().is_err(), "unexpected additional request");
        (output, log, requests)
    }
}
fn fresh() -> Vec<Reply> {
    vec![("404 Not Found", json!({})), ("201 Created", json!({}))]
}

#[test]
fn check_arguments_tags_and_package_extensions() {
    let d = tempfile::tempdir().unwrap();
    let mut pkg = package("1.0.0");
    write(d.path(), &pkg);
    for (args, msg) in [
        (vec!["a", "b", "c"], "EUSAGE: mod publish"),
        (
            vec!["--tag", "0.0.13"],
            "Tag name must not be a valid SemVer range: 0.0.13",
        ),
        (
            vec!["--tag", "@test"],
            r#"Invalid tag name "@test" of package "@npmcli/test-package@@test": Tags may not have any characters that encodeURIComponent encodes."#,
        ),
    ] {
        let (_, err, _) = Mock::new().run(d.path(), &args, vec![], false);
        assert!(err.contains(msg), "{err}");
    }
    pkg["packageExtensions"] = json!({"foo@1":{"dependencies":{"bar":"^1.0.0"}}});
    write(d.path(), &pkg);
    let (_, err, _) = Mock::new().run(d.path(), &[], vec![], false);
    assert!(err.contains("EPACKAGEEXTENSIONS") && err.contains("must not be published"));
}
#[test]
fn dry_run_without_auth() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), &package("1.0.0"));
    for policy in ["none", "root"] {
        let (output, log) = invoke(
            d.path(),
            &["--offline", "--dry-run", "--allow-directory", policy],
            true,
        );
        assert_eq!(output, "+ @npmcli/test-package@1.0.0\n");
        assert!(log.contains("publish This command requires you to be logged in to https://registry.npmjs.org/ (dry-run)"),"{log}");
    }
}
#[test]
fn publish_access_aliases_and_tarball_details() {
    for (value, access) in [
        ("private", "restricted"),
        ("restricted", "restricted"),
        ("public", "public"),
    ] {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            &json!({"name":"@npm/test-package","version":"1.0.0"}),
        );
        let mock = Mock::new();
        let url = mock.1.clone();
        let (output, log, requests) = mock.run(d.path(), &["--access", value], fresh(), true);
        assert_eq!(output, "+ @npm/test-package@1.0.0\n");
        assert_eq!(requests[1].0, "PUT /@npm%2ftest-package");
        let payload = &requests[1].1;
        assert_eq!(payload["access"], access);
        let shasum = payload["versions"]["1.0.0"]["dist"]["shasum"]
            .as_str()
            .unwrap();
        let sri = payload["versions"]["1.0.0"]["dist"]["integrity"]
            .as_str()
            .unwrap();
        let size = &payload["_attachments"]["@npm/test-package-1.0.0.tgz"]["length"];
        let lines = log
            .lines()
            .filter_map(|s| s.strip_prefix("mod notice "))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            lines,
            format!(
                "package: @npm/test-package@1.0.0\nTarball Contents\n55B package.json\nTarball Details\nname: @npm/test-package\nversion: 1.0.0\nfilename: npm-test-package-1.0.0.tgz\npackage size: {size} B\nunpacked size: 55 B\nshasum: {shasum}\nintegrity: {}[...]{}\ntotal files: 1\nPublishing to {url} with tag latest and {access} access",
                &sri[..20],
                &sri[80..]
            )
        );
    }
}
fn assert_json_report(out: &Value, body: &Value, bytes: u64) {
    let name = body["name"].as_str().unwrap();
    let version = body["dist-tags"]["latest"].as_str().unwrap();
    let dist = &body["versions"][version]["dist"];
    let file = format!(
        "{}-{version}.tgz",
        name.trim_start_matches('@').replace('/', "-")
    );
    let len = &body["_attachments"][format!("{name}-{version}.tgz")]["length"];
    assert_eq!(
        *out,
        json!({"id":format!("{name}@{version}"),"name":name,"version":version,"size":len,
 "unpackedSize":bytes,"shasum":dist["shasum"],"integrity":dist["integrity"],"filename":file,
 "files":[{"path":"package.json","size":bytes,"mode":420}],"entryCount":1,"bundled":[]})
    );
}
#[test]
fn json_tarball_report() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), &package("1.0.0"));
    let mock = Mock::new();
    let url = mock.1.clone();
    let (output, log, requests) = mock.run(d.path(), &["--json"], fresh(), true);
    assert_eq!(
        log,
        format!("mod notice Publishing to {url} with tag latest and default access\n")
    );
    let report: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(report.as_object().unwrap().len(), 1);
    assert_json_report(&report[PKG], &requests[1].1, 95);
}
#[test]
fn explicit_latest_for_prerelease() {
    for explicit in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mock = Mock::new();
        let mut pkg = package("1.0.0-0");
        pkg["publishConfig"] = json!({"registry":mock.1});
        write(d.path(), &pkg);
        if explicit {
            let (_, _, requests) = mock.run(d.path(), &["--tag", "latest"], fresh(), true);
            assert_eq!(requests[1].1["dist-tags"], json!({"latest":"1.0.0-0"}));
        } else {
            let (_, err, _) = mock.run(d.path(), &[], vec![], false);
            assert!(err.contains(
                "You must specify a tag using --tag when publishing a prerelease version"
            ));
        }
    }
}
#[test]
fn registry_version_guards() {
    let existing = json!({"name":PKG,"versions":{"50.0.0":{},"100.0.0":{},"102.0.0":{"deprecated":"oops"},"105.0.0-pre":{}}});
    for (version, tag, doc, error) in [
        (
            "99.0.0",
            "",
            existing.clone(),
            r#"Cannot implicitly apply the "latest" tag because previously published version 100.0.0 is higher than the new version 99.0.0. You must specify a tag using --tag."#,
        ),
        ("99.0.0", "latest", existing.clone(), ""),
        ("101.0.0", "", existing.clone(), ""),
        ("1.0.0", "", json!({"versions":{}}), ""),
        ("1.0.0", "", json!({}), ""),
        ("99.0.0", "next", existing.clone(), ""),
        (
            "100.0.0",
            "",
            existing.clone(),
            "You cannot publish over the previously published versions: 100.0.0.",
        ),
        (
            "50.0.0",
            "",
            existing,
            "You cannot publish over the previously published versions: 50.0.0.",
        ),
        (
            "1.0.0",
            "",
            json!({"name":"wrong","versions":{}}),
            "EMANIFESTMISMATCH",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut pkg = package(version);
        let mut args = vec![];
        match tag {
            "next" => pkg["publishConfig"] = json!({"tag":"next"}),
            "latest" => args.extend(["--tag", "latest"]),
            _ => (),
        }
        write(d.path(), &pkg);
        let mut replies = vec![("200 OK", doc)];
        if error.is_empty() {
            replies.push(("201 Created", json!({})))
        }
        let (_, log, requests) = Mock::new().run(d.path(), &args, replies, error.is_empty());
        assert_eq!(requests[0].0, "GET /@npmcli%2ftest-package");
        if error.is_empty() {
            let key = if tag == "next" { "next" } else { "latest" };
            assert_eq!(requests[1].0, "PUT /@npmcli%2ftest-package");
            assert_eq!(requests[1].1["dist-tags"], json!({(key):version}));
        } else {
            assert!(log.contains(error), "{log}");
        }
    }
}

fn workspaces() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let mut root = package("1.0.0");
    root["workspaces"] = json!(["workspace-a", "workspace-b", "workspace-c", "workspace-p"]);
    write(d.path(), &root);
    for (dir, pkg) in [
        (
            "workspace-a",
            json!({"name":"workspace-a","version":"1.2.3-a","repository":"http://repo.workspace-a/"}),
        ),
        (
            "workspace-b",
            json!({"name":"workspace-b","version":"1.2.3-n","repository":"https://github.com/npm/workspace-b"}),
        ),
        (
            "workspace-c",
            json!({"name":"workspace-n","version":"1.2.3-n"}),
        ),
        (
            "workspace-p",
            json!({"name":"workspace-p","version":"1.2.3-p","private":true}),
        ),
    ] {
        let path = d.path().join(dir);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    d
}
#[test]
fn all_workspaces() {
    for flag in ["--no-color", "--color=always", "--json"] {
        let d = workspaces();
        let mock = Mock::new();
        let (out, log, requests) = mock.run(
            d.path(),
            &["--workspaces", "--tag=latest", flag],
            (0..3).flat_map(|_| fresh()).collect(),
            true,
        );
        let names = ["workspace-a", "workspace-b", "workspace-n"];
        for (i, name) in names.iter().enumerate() {
            assert_eq!(requests[i * 2].0, format!("GET /{name}"));
            assert_eq!(requests[i * 2 + 1].0, format!("PUT /{name}"));
        }
        let normalized = "git+https://github.com/npm/workspace-b.git";
        assert_eq!(
            requests[3].1["versions"]["1.2.3-n"]["repository"]["url"],
            normalized
        );
        let source = fs::read_to_string(d.path().join("workspace-b/package.json")).unwrap();
        assert!(source.contains(r#""repository":"https://github.com/npm/workspace-b""#));
        if flag == "--json" {
            let obj: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(obj.as_object().unwrap().keys().collect::<Vec<_>>(), names);
            for (i, name) in names.iter().enumerate() {
                let dir = ["workspace-a", "workspace-b", "workspace-c"][i];
                let size = fs::metadata(d.path().join(dir).join("package.json"))
                    .unwrap()
                    .len();
                assert_json_report(&obj[name], &requests[i * 2 + 1].1, size);
            }
        } else {
            assert_eq!(
                out,
                "+ workspace-a@1.2.3-a\n+ workspace-b@1.2.3-n\n+ workspace-n@1.2.3-n\n"
            );
            let (label, name, private) = if flag == "--color=always" {
                (
                    "\x1b[94mpublish\x1b[39m",
                    "\x1b[36mworkspace-p\x1b[39m",
                    "\x1b[1mprivate\x1b[22m",
                )
            } else {
                ("publish", "workspace-p", "private")
            };
            let warnings: Vec<_> = log
                .lines()
                .filter_map(|s| s.strip_prefix("mod warn "))
                .collect();
            let fixed = format!(
                "{label} mod auto-corrected some errors in your package.json when publishing.  Please run \"mod pkg fix\" to address these errors."
            );
            let errors = format!("{label} errors corrected:");
            let correction =
                format!("{label} \"repository\" was changed from a string to an object");
            assert_eq!(
                warnings,
                [
                    fixed.clone(),
                    errors.clone(),
                    correction.clone(),
                    fixed,
                    errors,
                    correction,
                    format!("{label} \"repository.url\" was normalized to \"{normalized}\""),
                    format!("{label} Skipping workspace {name}, marked as {private}")
                ]
            );
        }
    }
}
#[test]
fn single_workspace() {
    let d = workspaces();
    let args = ["--tag=latest", "-w", "workspace-a"];
    let (out, _, requests) = Mock::new().run(d.path(), &args, fresh(), true);
    assert_eq!(requests[1].0, "PUT /workspace-a");
    assert_eq!(out, "+ workspace-a@1.2.3-a\n");
    let mut replies = fresh();
    replies[1].0 = "404 Not Found";
    let (_, log, _) = Mock::new().run(d.path(), &args, replies, false);
    assert!(log.contains("E404"), "{log}");
    let (_, err, _) = Mock::new().run(
        d.path(),
        &["--tag=latest", "-w", "workspace-x"],
        vec![],
        false,
    );
    assert!(
        err.contains("mod error No workspaces found:\nmod error   --workspace=workspace-x"),
        "{err}"
    );
}
#[test]
fn skip_private_scoped_workspace() {
    let d = workspaces();
    write(
        d.path(),
        &json!({"name":PKG,"version":"1.0.0","workspaces":["workspace-a","workspace-p"]}),
    );
    write(
        &d.path().join("workspace-p"),
        &json!({"name":"@scoped/workspace-p","private":true,"version":"1.2.3-p-scoped"}),
    );
    let (out, _, requests) =
        Mock::new().run(d.path(), &["--tag=latest", "--workspaces"], fresh(), true);
    assert_eq!(requests[1].0, "PUT /workspace-a");
    assert_eq!(out, "+ workspace-a@1.2.3-a\n");
}
#[test]
fn reject_later_registry_mismatch_before_any_publish() {
    let d = workspaces();
    write(
        &d.path().join("workspace-b"),
        &json!({"name":"workspace-b","version":"1.0.0","publishConfig":{"registry":"http://127.0.0.1:1/"}}),
    );
    let (_, err, _) = Mock::new().run(d.path(), &["--tag=latest", "--workspaces"], vec![], false);
    assert!(err.contains("EREGISTRY"), "{err}");
}
#[test]
fn different_package_from_workspace() {
    let d = workspaces();
    write(
        &d.path().join("dir/pkg"),
        &json!({"name":"pkg","version":"1.2.3"}),
    );
    let (out, _, requests) = Mock::new().run(
        &d.path().join("workspace-a"),
        &["--tag=latest", "../dir/pkg"],
        fresh(),
        true,
    );
    assert_eq!(requests[1].0, "PUT /pkg");
    assert_eq!(out, "+ pkg@1.2.3\n");
}
#[test]
fn ignore_scripts() {
    let d = tempfile::tempdir().unwrap();
    let mut pkg = package("1.0.0");
    let events = ["prepublishOnly", "prepublish", "publish", "postpublish"];
    for event in events {
        pkg["scripts"][event] = format!("echo ran > scripts-{event}").into();
    }
    write(d.path(), &pkg);
    let (out, _, _) = Mock::new().run(d.path(), &["--ignore-scripts"], fresh(), true);
    assert_eq!(out, "+ @npmcli/test-package@1.0.0\n");
    for event in events {
        assert!(!d.path().join(format!("scripts-{event}")).exists());
    }
}
#[cfg(unix)]
#[test]
fn script_shell_reaches_publish_hooks() {
    let d = tempfile::tempdir().unwrap();
    let mut pkg = package("1.0.0");
    for event in ["prepublishOnly", "publish", "postpublish"] {
        pkg["scripts"][event] =
            r#"test -n "$BASH_VERSION" && echo "$npm_lifecycle_event" >> hooks"#.into();
    }
    write(d.path(), &pkg);
    Mock::new().run(d.path(), &["--script-shell=/bin/bash"], fresh(), true);
    assert_eq!(
        fs::read_to_string(d.path().join("hooks")).unwrap(),
        "prepublishOnly\npublish\npostpublish\n"
    );
}
#[test]
fn prepare_reloads_publish_config() {
    for redirect in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut pkg = package("1.0.0");
        let mock = Mock::new();
        pkg["scripts"]["prepare"] = "node prepare.js".into();
        write(d.path(), &pkg);
        let registry = mock.1.clone();
        let initial = pkg.clone();
        let target = if redirect {
            "http://127.0.0.1:1/"
        } else {
            &registry
        };
        pkg["publishConfig"] = json!({"registry":target});
        fs::write(d.path().join("new.json"), pkg.to_string()).unwrap();
        fs::write(
            d.path().join("prepare.js"),
            "require('fs').copyFileSync('new.json','package.json')",
        )
        .unwrap();
        let (out, log, req) = mock.run(
            d.path(),
            &["--foreground-scripts=false"],
            if redirect { vec![] } else { fresh() },
            !redirect,
        );
        if redirect {
            assert!(log.contains("EREGISTRY"), "{log}");
            write(d.path(), &initial);
            let args = ["--dry-run", "--offline", "--foreground-scripts=false"];
            let (out, preview) = invoke(d.path(), &args, true);
            assert_eq!(out, "+ @npmcli/test-package@1.0.0\n");
            assert!(preview.contains(&format!("Publishing to {target}")));
        } else {
            assert_eq!(out, "+ @npmcli/test-package@1.0.0\n");
            assert_eq!(req[1].0, "PUT /@npmcli%2ftest-package");
            assert!(log.contains(&format!("Publishing to {target}")), "{log}");
            assert_eq!(
                req[1].1["versions"]["1.0.0"]["publishConfig"],
                pkg["publishConfig"]
            );
        }
    }
}

#[test]
fn publish_existing_tarball() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        &json!({"name":"test-tar-package","description":"this was from a tarball","version":"1.0.0"}),
    );
    fs::write(d.path().join("index.js"), r#"console.log("hello world"}"#).unwrap();
    let options = modpkg_libnpmpack::Options {
        dry_run: true,
        destination: d.path().into(),
        ignore_scripts: true,
        foreground: false,
        workspace_prefix: None,
        global_ignore_file: None,
    };
    let archive = modpkg_libnpmpack::Package::load(d.path())
        .unwrap()
        .archive(&options, &[])
        .unwrap();
    fs::write(d.path().join("tarball.tgz"), &archive.data).unwrap();
    let mock = Mock::new();
    let url = mock.1.clone();
    let (out, log, req) = mock.run(d.path(), &["tarball.tgz"], fresh(), true);
    assert_eq!(out, "+ test-tar-package@1.0.0\n");
    assert_eq!(req[1].0, "PUT /test-tar-package");
    let sha = archive.contents["shasum"].as_str().unwrap();
    let sri = archive.contents["integrity"].as_str().unwrap();
    let lines = log
        .lines()
        .filter_map(|s| s.strip_prefix("mod notice "))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        lines,
        format!(
            "package: test-tar-package@1.0.0\nTarball Contents\n26B index.js\n98B package.json\nTarball Details\nname: test-tar-package\nversion: 1.0.0\nfilename: test-tar-package-1.0.0.tgz\npackage size: {} B\nunpacked size: 124 B\nshasum: {sha}\nintegrity: {}[...]{}\ntotal files: 2\nPublishing to {url} with tag latest and default access",
            archive.data.len(),
            &sri[..20],
            &sri[80..]
        )
    );
}

#[test]
fn foreground_scripts() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("package.json"),json!({"name":"test-fg-scripts","version":"0.0.0","scripts":{"prepack":"echo prepack!","postpack":"echo postpack!"}}).to_string()).unwrap();
    for foreground in [true, false] {
        let mut args = vec!["--dry-run"];
        if !foreground {
            args.push("--foreground-scripts=false");
        }
        let mock = Mock::new();
        let url = mock.1.clone();
        let (out, log, _) = mock.run(d.path(), &args, vec![], true);
        if foreground {
            assert!(
                out.contains("prepack!")
                    && out.contains("postpack!")
                    && out.ends_with("+ test-fg-scripts@0.0.0\n"),
                "{out}"
            );
        } else {
            assert_eq!(out, "+ test-fg-scripts@0.0.0\n");
        }
        let lines = log
            .lines()
            .filter_map(|s| s.strip_prefix("mod notice "))
            .map(|s| {
                s.split_once(": ")
                    .filter(|(k, _)| matches!(*k, "package size" | "shasum" | "integrity"))
                    .map_or(s, |(k, _)| k)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let prefix = if foreground {
            concat!(
                "run test-fg-scripts@0.0.0 prepack\nrun echo prepack!\n",
                "run test-fg-scripts@0.0.0 postpack\nrun echo postpack!\n"
            )
        } else {
            ""
        };
        let reports: Vec<_> = out.lines().filter(|s| s.starts_with("+ ")).collect();
        assert_eq!(reports, ["+ test-fg-scripts@0.0.0"]);
        assert_eq!(
            lines,
            format!(
                "{prefix}package: test-fg-scripts@0.0.0\nTarball Contents\n110B package.json\nTarball Details\nname: test-fg-scripts\nversion: 0.0.0\nfilename: test-fg-scripts-0.0.0.tgz\npackage size\nunpacked size: 110 B\nshasum\nintegrity\ntotal files: 1\nPublishing to {url} with tag latest and default access (dry-run)"
            )
        );
    }
}

#[test]
fn provenance_preflight_never_uploads_or_runs_scripts() {
    let d = tempfile::tempdir().unwrap();
    let mut pkg = package("1.0.0");
    pkg["scripts"]["prepublishOnly"] = "echo ran > ran".into();
    write(d.path(), &pkg);
    fs::write(d.path().join("bad.json"), "fixture-private-content").unwrap();
    for (args, message) in [
        (
            vec!["--provenance", "--provenance-file", "bad.json"],
            "cannot be used together",
        ),
        (
            vec!["--provenance-file=bad.json"],
            "Invalid provenance provided",
        ),
    ] {
        let (_, log, requests) = Mock::new().run(d.path(), &args, vec![], false);
        assert!(requests.is_empty());
        assert!(
            log.contains(message) && !log.contains("fixture-private-content"),
            "{log}"
        );
        assert!(!d.path().join("ran").exists());
    }
}

#[test]
fn preview_uses_publish_config_registry_and_warns_on_unknown_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut pkg = package("1.0.0");
    let registry = Mock::new();
    pkg["publishConfig"] = json!({"other":"fixture-private-content","registry":registry.1});
    for event in ["prepublishOnly", "prepublish", "publish", "postpublish"] {
        pkg["scripts"][event] = format!("echo ran > scripts-{event}").into();
    }
    write(d.path(), &pkg);
    let (out, log) = invoke(d.path(), &["--dry-run", "--offline"], true);
    assert_eq!(out, "+ @npmcli/test-package@1.0.0\n");
    assert!(
        log.contains(&format!("Publishing to {}", registry.1))
            && log.contains(r#"Unknown publishConfig config "other""#)
            && !log.contains("fixture-private-content"),
        "{log}"
    );
    for event in ["prepublishOnly", "publish", "postpublish"] {
        assert!(d.path().join(format!("scripts-{event}")).exists());
    }
    assert!(!d.path().join("scripts-prepublish").exists());
    let override_registry = Mock::new();
    let (_, log) = invoke(
        d.path(),
        &["--dry-run", "--offline", "--registry", &override_registry.1],
        true,
    );
    assert!(log.contains(&format!("Publishing to {}", override_registry.1)));
}

// npm/cli test/lib/commands/publish.js:864. Keep npm's stable package fields
// and snapshot. Substitute small values for the ten changing metadata fields.
#[test]
fn prepared_registry_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixture = include_str!("fixtures/publish-npm.json");
    let pkg: Value = serde_json::from_str(fixture).unwrap();
    write(root, &pkg);
    fs::write(root.join("README.md"), "Package documentation").unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    for bin in ["npm-cli.js", "npx-cli.js"] {
        fs::write(root.join("bin").join(bin), "").unwrap();
    }
    let args = ["--tag", "latest", "--ignore-scripts"];
    let (_, _, requests) = Mock::new().run(root, &args, fresh(), true);
    assert_eq!(requests[1].0, "PUT /npm");
    let version = pkg["version"].as_str().unwrap();
    let mut manifest = requests[1].1["versions"][version].clone();
    assert_eq!(manifest["readme"], "Package documentation");
    assert_eq!(
        manifest["contributors"],
        json!([{"name":"Example Contributor"}])
    );
    let fields = manifest.as_object_mut().unwrap();
    for name in [
        "contributors",
        "bundleDependencies",
        "dependencies",
        "devDependencies",
        "templateOSS",
        "scripts",
        "tap",
        "readme",
        "engines",
        "workspaces",
    ] {
        let value = fields.shift_remove(name).unwrap();
        if !matches!(name, "readme" | "contributors") {
            assert_eq!(value, pkg[name], "{name}");
        }
    }
    // Remove only the transport fields added after npm's mocked libpub call.
    for key in ["gitHead", "dist", "_nodeVersion", "_npmVersion"] {
        fields.shift_remove(key);
    }
    assert_eq!(manifest["_id"], format!("npm@{version}"));
    assert_eq!(manifest["version"], version);
    manifest["_id"] = "npm@{VERSION}".into();
    manifest["version"] = "{VERSION}".into();
    let snapshot = include_str!("fixtures/publish-npm-expected.json");
    assert_eq!(manifest, serde_json::from_str::<Value>(snapshot).unwrap());
    let original = fs::read(root.join("package.json")).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&original).unwrap(), pkg);
}

#[test]
fn registry_metadata_comes_from_packed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut pkg = package("1.0.0");
    pkg["scripts"]["postpack"] = "node replace.js".into();
    write(root, &pkg);
    fs::write(root.join("README.md"), "Packed contents").unwrap();
    fs::write(root.join("AUTHORS"), "# Comment\nPacked Author\n").unwrap();
    fs::write(
        root.join("replace.js"),
        "for (const f of ['README.md','AUTHORS']) require('fs').writeFileSync(f,'Changed')",
    )
    .unwrap();
    let (_, _, requests) = Mock::new().run(root, &[], fresh(), true);
    for file in ["README.md", "AUTHORS"] {
        assert_eq!(fs::read_to_string(root.join(file)).unwrap(), "Changed");
    }
    let manifest = &requests[1].1["versions"]["1.0.0"];
    assert_eq!(manifest["readme"], "Packed contents");
    assert_eq!(manifest["contributors"], json!([{"name":"Packed Author"}]));
}

// npm/cli test/lib/commands/publish.js:962,1083.
#[test]
fn explicit_force_skips_version_lookup() {
    for version in ["1.0.0-0", "99.0.0"] {
        let d = tempfile::tempdir().unwrap();
        let mock = Mock::new();
        let mut pkg = package(version);
        pkg["publishConfig"] = json!({"registry":mock.1});
        write(d.path(), &pkg);
        let (_, _, requests) = mock.run(
            d.path(),
            &["--force"],
            vec![("201 Created", json!({}))],
            true,
        );
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, "PUT /@npmcli%2ftest-package");
        assert_eq!(requests[0].1["dist-tags"], json!({"latest":version}));
    }
}

#[test]
fn force_keeps_private_and_destination_checks() {
    let d = tempfile::tempdir().unwrap();
    let mut pkg = package("1.0.0");
    pkg["private"] = true.into();
    write(d.path(), &pkg);
    let (_, err, _) = Mock::new().run(d.path(), &["--force"], vec![], false);
    assert!(err.contains("EPRIVATE"), "{err}");
    pkg["private"] = false.into();
    pkg["publishConfig"] = json!({"registry":"https://example.invalid/"});
    write(d.path(), &pkg);
    let (_, err, _) = Mock::new().run(d.path(), &["--force"], vec![], false);
    assert!(err.contains("EREGISTRY"), "{err}");
    write(d.path(), &package("1.0.0-0"));
    let (_, err, _) = Mock::new().run(d.path(), &["--force", "--no-force"], vec![], false);
    assert!(err.contains("prerelease"), "{err}");
}
