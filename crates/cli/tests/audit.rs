//! Read-only audit against an isolated registry. Every package and advisory is synthetic.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};
fn invoke(d: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
    for key in std::env::vars_os().map(|(k, _)| k) {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            command.env_remove(key);
        }
    }
    command
        .current_dir(d)
        .env("HOME", d)
        .env("PREFIX", d)
        .env("npm_config_cache", d.join("cache"))
        .args(args)
        .output()
        .unwrap()
}
fn project(d: &Path) {
    let doc = json!({"lockfileVersion":3,"packages":{
        "":{"name":"private-root","version":"1.0.0","dependencies":{"alias":"npm:example@^1.0.0"},"devDependencies":{"tool":"1.0.0"}},
        "node_modules/alias":{"name":"example","version":"1.2.0","resolved":"https://example.invalid/internal.tgz"},
        "node_modules/alias/node_modules/example":{"version":"1.2.0"},
        "node_modules/example":{"version":"2.0.0"},
        "node_modules/tool":{"version":"1.0.0","dev":true},
        "packages/private":{"name":"local","version":"1.0.0"},
        "node_modules/local":{"link":true,"resolved":"packages/private"}
    }});
    fs::write(d.join("package-lock.json"), doc.to_string()).unwrap();
}

#[test]
fn prerequisites() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join(".npmrc"), "registry=http://127.0.0.1:1/").unwrap();
    let out = invoke(d, &["audit"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENOLOCK"));
    fs::write(
        d.join("package-lock.json"),
        r#"{"lockfileVersion":3,"packages":{"":{}}}"#,
    )
    .unwrap();
    let out = invoke(d, &["audit", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["metadata"]["vulnerabilities"]["total"], 0);
    project(d);
    for (flag, code) in [
        ("--offline", "ENOTCACHED"),
        ("--audit-level=silly", "EUSAGE"),
        ("fix", "EUSAGE"),
    ] {
        let out = invoke(d, &["audit", flag]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(code),
            "{out:?}"
        );
    }
}

fn registry(response: &str, level: &str) -> Output {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    project(d);
    let original = fs::read(d.join("package-lock.json")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(
        d.join(".npmrc"),
        format!(
            "registry=http://{}/mirror/\nfetch-timeout=2000",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let response = response.to_owned();
    let worker = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        use std::io::{BufRead, BufReader};
        let mut input = BufReader::new(stream);
        let mut header = String::new();
        input.read_line(&mut header).unwrap();
        assert!(header.starts_with("POST /mirror/-/npm/v1/security/advisories/bulk "));
        let mut size = None;
        loop {
            header.clear();
            assert_ne!(input.read_line(&mut header).unwrap(), 0);
            if header == "\r\n" {
                break;
            }
            if let Some(len) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
                size = Some(len.trim().parse::<usize>().unwrap());
            }
        }
        let mut payload = vec![0; size.unwrap()];
        input.read_exact(&mut payload).unwrap();
        let data: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(data, json!({"example":["1.2.0","2.0.0"]}));
        write!(input.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
    });
    let out = invoke(
        d,
        &["audit", "--omit=dev", "--json", "--audit-level", level],
    );
    assert!(
        !out.stdout.is_empty() || String::from_utf8_lossy(&out.stderr).contains("EAUDIT"),
        "{out:?}"
    );
    worker.join().unwrap();
    assert_eq!(fs::read(d.join("package-lock.json")).unwrap(), original);
    out
}

#[test]
fn bulk_advisory() {
    let fixture=json!({"example":[
        {"id":7,"title":"Fixture advisory","severity":"high","vulnerable_versions":"<2.0.0","url":"https://example.invalid/advisory"},
        {"id":8,"title":"Other versions","severity":"critical","vulnerable_versions":"^3.0.0"}
    ]}).to_string();
    for (level, status) in [("moderate", 1), ("high", 1), ("critical", 0), ("none", 0)] {
        let out = registry(&fixture, level);
        assert_eq!(out.status.code(), Some(status), "{out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["auditReportVersion"], 2);
        let counts = &result["metadata"]["vulnerabilities"];
        assert_eq!(counts["total"], 1);
        assert_eq!(counts["high"], 1);
        assert_eq!(counts["critical"], 0);
        let item = &result["vulnerabilities"]["example"];
        assert_eq!(item["via"][0]["source"], 7);
        assert_eq!(item["isDirect"], true);
        assert_eq!(
            item["nodes"],
            json!([
                "node_modules/alias",
                "node_modules/alias/node_modules/example"
            ])
        );
    }
}

#[test]
fn malformed_response_is_not_a_clean_report() {
    for response in ["not JSON", "[]", r#"{"example":[{}]}"#] {
        let out = registry(response, "low");
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("EAUDIT"));
    }
}
