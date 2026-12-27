//! Local scenarios from npm/cli test/lib/commands/exec.js and libnpmexec/test/local.js.
use std::{fs, path::Path, process::Command};

fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .arg("exec")
        .args(args)
        .output()
        .unwrap()
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::create_dir_all(dir.join("node_modules/@npmcli/foo")).unwrap();
    fs::write(
        dir.join("node_modules/@npmcli/foo/package.json"),
        r#"{"name":"@npmcli/foo","version":"1.2.3","bin":{"tool":"run.js"}}"#,
    )
    .unwrap();
    let bin = dir.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(bin.join("tool"),"#!/bin/sh\necho \"$npm_package_name $npm_lifecycle_event\"\nprintf '%s\\n' \"$@\"\nexit 7\n").unwrap();
        fs::set_permissions(bin.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(bin.join("tool.cmd"),"@echo off\r\necho %npm_package_name% %npm_lifecycle_event%\r\necho %~1\r\necho %~2\r\nexit /B 7\r\n").unwrap();
    tmp
}

#[test]
fn local_bins_and_packages() {
    let tmp = fixture();
    let sub = tmp.path().join("sub");
    fs::create_dir(&sub).unwrap();
    for args in [
        vec!["--", "tool", "--json", "one two"],
        vec!["@npmcli/foo@^1", "--json", "one two"],
        vec!["--package=@npmcli/foo", "--", "tool", "--json", "one two"],
        vec![
            "--package",
            "@npmcli/foo@1.2.3",
            "-c",
            "tool --json \"one two\"",
        ],
    ] {
        let out = run(&sub, &args);
        assert_eq!(out.status.code(), Some(7), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "app npx\n--json\none two\n"
        );
    }
}

#[test]
fn missing_and_invalid_inputs_do_not_execute() {
    let tmp = fixture();
    for args in [
        vec!["--call", "tool", "arg"],
        vec!["--", "missingtool"],
        vec!["--package=@npmcli/foo@^2", "tool"],
        vec!["--", "../.bin/tool"],
        vec!["-c"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
#[cfg(unix)]
fn forwards_metacharacters_literally() {
    let tmp = fixture();
    let name = "tool '$(touch invoked)";
    let bin = tmp.path().join("node_modules/.bin");
    fs::rename(bin.join("tool"), bin.join(name)).unwrap();
    let arg = "it's $(touch invoked) && echo injected";
    let out = run(tmp.path(), &["--", name, arg]);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("app npx\n{arg}\n")
    );
    assert!(!tmp.path().join("invoked").exists());
}

#[test]
fn workspace_self_bin_and_forwarded_flags() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","workspaces":["packages/*"]}"#,
    )
    .unwrap();
    let child = root.join("packages/demo");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"demo","bin":{"tool":"tool.cjs"}}"#,
    )
    .unwrap();
    fs::write(child.join("tool.cjs"),r#"console.log(JSON.stringify([process.env.npm_command,process.env.npm_package_name,...process.argv.slice(2)]))"#).unwrap();
    for args in [
        vec!["-w", "demo", "--", "tool", "-w", "another", "--workspaces"],
        vec!["--workspace=demo", "tool", "-w", "another", "--workspaces"],
    ] {
        let out = run(root, &args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            serde_json::json!(["exec", "demo", "-w", "another", "--workspaces"])
        );
    }
}

#[test]
#[cfg(unix)]
fn script_shell_precedence() {
    let tmp = fixture();
    fs::write(
        tmp.path().join(".npmrc"),
        "script-shell=/not/a/real/shell\n",
    )
    .unwrap();
    assert!(!run(tmp.path(), &["-c", "echo ok"]).status.success());
    let result = run(
        tmp.path(),
        &[
            "--script-shell=/bin/sh",
            "-c",
            "echo $npm_command $npm_config_script_shell",
        ],
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"exec /bin/sh\n");
}

#[test]
fn registry_requires_yes_and_uses_persistent_cache() {
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("project");
    let source = root.join("source");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&source).unwrap();
    let original = r#"{"name":"app","version":"1.0.0"}"#;
    fs::write(project.join("package.json"), original).unwrap();
    fs::write(project.join(".npmrc"), "yes=true\n").unwrap();
    let mut pkg = json!({"name":"demo","version":"1.0.0","bin":{"example":"tool.cjs"},"scripts":{"postinstall":"exit 9"}});
    fs::write(source.join("package.json"), pkg.to_string()).unwrap();
    fs::write(source.join("tool.cjs"),"#!/usr/bin/env node\nconsole.log(JSON.stringify([process.env.npm_package_name,__dirname,process.cwd(),...process.argv.slice(2)]))\n").unwrap();
    let archive = modpkg_libnpmpack::Package::load(&source)
        .unwrap()
        .archive(
            &modpkg_libnpmpack::Options {
                dry_run: true,
                destination: source.clone(),
                ignore_scripts: true,
                foreground: false,
                workspace_prefix: None,
                global_ignore_file: None,
            },
            &[],
        )
        .unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let call = |args: &[&str]| {
        let mut flags = vec![
            "--registry",
            &base,
            "--cache",
            "../cache",
            "--fetch-retries=0",
            "--fetch-timeout=2000",
        ];
        flags.extend_from_slice(args);
        run(&project, &flags)
    };
    for args in [
        vec!["demo@1"],
        vec!["--yes", "--no-install", "demo@1"],
        vec!["--yes", "file:./dir"],
        vec!["--yes", "--package=demo", "--call", "example", "extra"],
    ] {
        assert!(!call(&args).status.success());
        assert_eq!(
            server.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    pkg["dist"] =
        json!({"tarball":format!("{base}/pkg.tgz"),"integrity":archive.contents["integrity"]});
    let meta = json!({"name":"demo","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":pkg}});
    let worker = thread::spawn(move || {
        for (path, body) in [
            ("/demo", meta.to_string().into_bytes()),
            ("/pkg.tgz", archive.data),
        ] {
            let deadline = Instant::now() + Duration::from_secs(6);
            let stream = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(Instant::now() < deadline, "missing GET {path}");
                thread::sleep(Duration::from_millis(5))
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0)
            }
            assert!(head.starts_with(&format!("GET {path} ")));
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            reader.get_mut().write_all(&body).unwrap();
        }
    });
    for args in [
        vec!["--yes", "--", "demo@1", "a b", "--json"],
        vec![
            "-y",
            "--offline",
            "--package=demo",
            "--",
            "example",
            "a b",
            "--json",
        ],
    ] {
        let output = call(&args);
        assert!(output.status.success(), "{output:?}");
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(data[0], "app");
        let hash = if args.contains(&"demo@1") {
            "9381359718393ae9"
        } else {
            "26c669cd0814ac40"
        };
        let cached = root.join("cache/_npx").join(hash).join("node_modules/demo");
        assert_eq!(
            Path::new(data[1].as_str().unwrap()).canonicalize().unwrap(),
            cached.canonicalize().unwrap()
        );
        assert!(cached.join("package.json").is_file());
        assert_eq!(
            fs::canonicalize(data[2].as_str().unwrap()).unwrap(),
            project.canonicalize().unwrap()
        );
        assert_eq!(data[3], "a b");
        assert_eq!(data[4], "--json");
        assert_eq!(
            fs::read_to_string(project.join("package.json")).unwrap(),
            original
        );
        assert!(!project.join("node_modules").exists());
        assert!(!project.join("package-lock.json").exists());
    }
    worker.join().unwrap();
}

#[test]
fn forwarded_prefix_after_binary_is_not_an_exec_option() {
    let tmp = fixture();
    for args in [
        vec!["--", "tool", "--prefix", "absent"],
        vec!["tool", "--prefix", "absent"],
        vec!["--package", "@npmcli/foo", "tool", "--prefix", "absent"],
        vec!["@npmcli/foo@1", "--prefix", "absent"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(7), "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "app npx\n--prefix\nabsent\n"
        );
    }
}
