//! npm/cli test/lib/commands/audit.js cases 129 and 2349.
//! Resolve, repair and extract only a synthetic archive served on loopback.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
};

fn repair(policy: Option<bool>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let name = if policy.is_some() {
        "canvas"
    } else {
        "test-dep-a"
    };
    let mut project = json!({"name":"test-dep","version":"1.0.0","dependencies":{(name):"*"}});
    let mut next = json!({"name":name,"version":"1.0.1"});
    if let Some(allow) = policy {
        project["allowScripts"] = json!({(name):allow});
        next["scripts"] =
            json!({"install":"node -e \"require('fs').writeFileSync('ran.txt','fixture')\""});
    }
    let lock = json!({"name":"test-dep","version":"1.0.0","lockfileVersion":2,"requires":true,
        "packages":{"":{"xname":"scratch","version":"1.0.0","dependencies":{(name):"*"},"devDependencies":{}},
        (format!("node_modules/{name}")):{"name":name,"version":"1.0.0"}},"dependencies":{(name):{"version":"1.0.0"}}});
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let src = root.join("fixed");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("package.json"), next.to_string()).unwrap();
    fs::write(src.join("fixed.txt"), "fixed test-dep-a").unwrap();
    let data = Package::load(&src)
        .unwrap()
        .archive(
            &Options {
                dry_run: true,
                ignore_scripts: true,
                foreground: false,
                destination: root.into(),
                workspace_prefix: None,
                global_ignore_file: None,
            },
            &[],
        )
        .unwrap()
        .data;
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let resolved = format!("http://{addr}/{name}/-/{name}-1.0.1.tgz");
    let integrity = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
    next["dist"] = json!({"tarball":resolved,"integrity":integrity});
    let pack = json!({"name":name,"dist-tags":{"latest":"1.0.1"},"versions":{"1.0.0":{"name":name,"version":"1.0.0"},"1.0.1":next}});
    let worker = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for stream in server.incoming() {
            let mut connection = stream.unwrap();
            connection
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut input = BufReader::new(&connection);
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            if line.is_empty() {
                break;
            }
            let mut length = 0;
            loop {
                let mut header = String::new();
                assert_ne!(input.read_line(&mut header).unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(s) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
                    length = s.trim().parse().unwrap();
                }
            }
            let response = if line.starts_with("POST /-/npm/v1/security/advisories/bulk ") {
                let mut body = vec![0; length];
                input.read_exact(&mut body).unwrap();
                requests.push(serde_json::from_slice::<Value>(&body).unwrap());
                if requests.len()==1{
                    json!({(name):[{"id":100,"severity":"high","title":"Test advisory 100","vulnerable_versions":"1.0.0"}]})
                }else{json!({(name):[]})}.to_string().into_bytes()
            } else if line.starts_with(&format!("GET /{name} ")) {
                pack.to_string().into_bytes()
            } else {
                assert!(
                    line.starts_with(&format!("GET /{name}/-/{name}-1.0.1.tgz ")),
                    "{line}"
                );
                data.clone()
            };
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.len()
            )
            .unwrap();
            connection.write_all(&response).unwrap();
        }
        requests
    });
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
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("NO_PROXY", "*")
        .args([
            "audit",
            "fix",
            "--fetch-retries=0",
            "--registry",
            &format!("http://{addr}/"),
        ])
        .output()
        .unwrap();
    drop(TcpStream::connect(addr).unwrap());
    let requests = worker.join().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        requests,
        [json!({(name):["1.0.0"]}), json!({(name):["1.0.1"]})]
    );
    let installed = root.join("node_modules").join(name);
    assert_eq!(
        fs::read_to_string(installed.join("fixed.txt")).unwrap(),
        "fixed test-dep-a"
    );
    if let Some(allowed) = policy {
        assert_eq!(installed.join("ran.txt").exists(), allowed, "{out:?}");
        return;
    }
    let actual: Value =
        serde_json::from_slice(&fs::read(root.join("package-lock.json")).unwrap()).unwrap();
    let fixed = json!({"version":"1.0.1","resolved":resolved,"integrity":integrity});
    assert_eq!(
        actual,
        json!({"name":"test-dep","version":"1.0.0","lockfileVersion":2,"requires":true,"packages":{"":project,"node_modules/test-dep-a":fixed},"dependencies":{"test-dep-a":fixed}})
    );
    let text = String::from_utf8(out.stdout).unwrap();
    let (time, tail) = text.split_once(" in ").unwrap_or_else(|| panic!("{text}"));
    assert_eq!(time, "\nadded 1 package, and audited 2 packages");
    assert_eq!(
        tail.split_once('\n').unwrap().1,
        "\nfound 0 vulnerabilities\n"
    );
}
#[test]
fn audit_fix_bulk_endpoint() {
    repair(None);
}
#[test]
fn audit_fix_honors_allow_scripts() {
    repair(Some(true));
    repair(Some(false));
}
