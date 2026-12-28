//! npm/cli test/lib/commands/dist-tag.js. Only loopback traffic and fake tokens.
use super::*;
use modpkg_config::oidc::Provider;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

#[derive(Clone, Copy)]
enum Mode {
    Github,
    Gitlab,
    Circle,
    Local,
    NoPermission,
    NoIdentity,
    Failed,
    Empty,
}

struct Mock<'a> {
    mode: Mode,
    package: &'a str,
    token: &'a str,
}

impl IdentitySource for Mock<'_> {
    fn identity(&self) -> Identity<'_> {
        let provider = match self.mode {
            Mode::Gitlab => Provider::Gitlab,
            Mode::Circle => Provider::Circle,
            Mode::Local => Provider::Unsupported,
            _ => Provider::Github {
                request_permitted: !matches!(self.mode, Mode::NoPermission),
            },
        };
        Identity {
            provider,
            token: matches!(self.mode, Mode::Gitlab | Mode::Circle).then_some("fixture-id"),
        }
    }

    fn request(&self, audience: &str) -> Option<String> {
        assert_eq!(audience, "npm:127.0.0.1");
        assert!(!matches!(
            self.mode,
            Mode::NoPermission | Mode::Local | Mode::Gitlab | Mode::Circle
        ));
        (!matches!(self.mode, Mode::NoIdentity)).then(|| "fixture-id".into())
    }

    fn exchange(&self, url: &str, identity: &str) -> std::io::Result<Option<String>> {
        assert_eq!(identity, "fixture-id");
        let path = url::Url::parse(url).unwrap();
        assert_eq!(
            path.path().to_ascii_lowercase(),
            format!("/-/npm/v1/oidc/token/exchange/package/{}", self.package)
        );
        match self.mode {
            Mode::Failed => Err(std::io::Error::other("exchange failed")),
            Mode::Empty => Ok(None),
            Mode::Local | Mode::NoPermission | Mode::NoIdentity => unreachable!(),
            _ => Ok(Some(self.token.to_owned())),
        }
    }
}

fn verify(
    session: &mut TagSession,
    mode: Mode,
    name: &str,
    expected: &str,
    change: Option<bool>,
    scoped: bool,
) {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let registry = format!("http://{addr}/");
    let key = format!("//{addr}/:_authToken");
    let mut cli = BTreeMap::from([
        ("registry".into(), registry.clone()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "4000".into()),
        (key.clone(), "fallback".into()),
    ]);
    if scoped {
        cli.insert("@npmcli:registry".into(), registry);
        cli.insert("registry".into(), "http://127.0.0.1:1/".into());
    }
    let cfg = Config::load_from(root.path(), &BTreeMap::new(), &cli, None).unwrap();
    let package = name.replace('/', "%2f");
    let mock = Mock {
        mode,
        package: &package,
        token: if expected == "fallback" {
            "wrong"
        } else {
            expected
        },
    };
    let fields = match change {
        Some(true) => vec![format!("{name}@2.0.0"), "next".into()],
        Some(false) => vec![name.into(), "old".into()],
        None => vec![name.into()],
    };
    let server = serve(listener, 1 + usize::from(change.is_some()));
    run_with(
        &cfg,
        &fields,
        change,
        "usage",
        Some((session, &mock)),
        root.path(),
    )
    .unwrap();
    let requests = server.join().unwrap();
    let path = format!("/-/package/{package}/dist-tags");
    for (index, (request, auth, body)) in requests.iter().enumerate() {
        assert_eq!(auth, &format!("Bearer {expected}"));
        let target = if index == 0 {
            format!("GET {path}")
        } else if change == Some(true) {
            assert_eq!(body.as_slice(), br#""2.0.0""#);
            format!("PUT {path}/next")
        } else {
            format!("DELETE {path}/old")
        };
        assert!(
            request
                .to_ascii_lowercase()
                .starts_with(&target.to_ascii_lowercase())
        );
    }
    assert_eq!(cfg.get(&key), Some("fallback"));
}

fn single(mode: Mode, token: &str, change: Option<bool>, scoped: bool) {
    verify(
        &mut TagSession::default(),
        mode,
        "@npmcli/test-package",
        token,
        change,
        scoped,
    );
}

#[test]
fn list_with_exchange() {
    single(Mode::Github, "temporary", None, false);
}

#[test]
fn add_with_exchange() {
    single(Mode::Github, "temporary", Some(true), false);
}

#[test]
fn remove_with_exchange() {
    single(Mode::Github, "temporary", Some(false), false);
}

#[test]
fn scoped_exchange() {
    single(Mode::Github, "temporary", None, true);
}

#[test]
fn use_supplied_identity() {
    for mode in [Mode::Gitlab, Mode::Circle] {
        single(mode, "temporary", None, false);
    }
}

#[test]
fn fallback_after_exchange_failure() {
    for mode in [
        Mode::Local,
        Mode::NoPermission,
        Mode::NoIdentity,
        Mode::Failed,
        Mode::Empty,
    ] {
        single(mode, "fallback", None, false);
    }
}

type Request = (String, String, Vec<u8>);

fn serve(listener: TcpListener, count: usize) -> thread::JoinHandle<Vec<Request>> {
    thread::spawn(move || {
        let mut received = Vec::new();
        for _ in 0..count {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let mut auth = String::new();
            let mut len = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                    break;
                }
                let (header, value) = line.split_once(':').unwrap();
                if header.eq_ignore_ascii_case("authorization") {
                    auth = value.trim().to_owned();
                } else if header.eq_ignore_ascii_case("content-length") {
                    len = value.trim().parse::<usize>().unwrap();
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            received.push((request, auth, body));
            let tags = r#"{"latest":"1.0.0","old":"0.9.0"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tags}",
                tags.len()
            )
            .unwrap();
        }
        received
    })
}

struct WorkspaceSource;

impl IdentitySource for WorkspaceSource {
    fn identity(&self) -> Identity<'_> {
        Identity {
            provider: Provider::Gitlab,
            token: Some("fixture-id"),
        }
    }

    fn request(&self, _: &str) -> Option<String> {
        unreachable!()
    }

    fn exchange(&self, url: &str, identity: &str) -> std::io::Result<Option<String>> {
        assert_eq!(identity, "fixture-id");
        match url.rsplit('/').next().unwrap() {
            "workspace-a" => Ok(Some("first".into())),
            "workspace-b" => Err(std::io::Error::other("not configured")),
            "workspace-c" => Ok(Some("third".into())),
            _ => panic!("unexpected package"),
        }
    }
}

fn check_list(packages: &[(&str, &str)], current: bool) {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let key = format!("//{addr}/:_authToken");
    let cli = BTreeMap::from([
        ("registry".into(), format!("http://{addr}/")),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "4000".into()),
        (key.clone(), "fallback".into()),
    ]);
    let cfg = Config::load_from(root.path(), &BTreeMap::new(), &cli, None).unwrap();
    let server = serve(listener, packages.len());
    if current {
        std::fs::write(
            root.path().join("package.json"),
            r#"{"name":"workspace-a","version":"1.0.0"}"#,
        )
        .unwrap();
        run_with(
            &cfg,
            &[],
            None,
            "usage",
            Some((&mut TagSession::default(), &WorkspaceSource)),
            root.path(),
        )
        .unwrap();
    } else {
        let names = packages.iter().map(|(name, _)| Some((*name).to_owned()));
        list_workspaces(&cfg, names, "usage", Some(&WorkspaceSource)).unwrap();
    }
    let received = server.join().unwrap();
    assert_eq!(received.len(), packages.len());
    for ((request, auth, _), (name, token)) in received.into_iter().zip(packages) {
        assert!(request.starts_with(&format!("GET /-/package/{name}/dist-tags ")));
        assert_eq!(auth, format!("Bearer {token}"));
    }
    assert_eq!(cfg.get(&key), Some("fallback"));
}

#[test]
fn resolve_current_package_before_exchange() {
    check_list(&[("workspace-a", "first")], true);
}

#[test]
fn workspace_specific_exchange() {
    check_list(&[("workspace-a", "first"), ("workspace-c", "third")], false);
}

#[test]
fn workspace_exchange_failure_restores_fallback() {
    check_list(
        &[
            ("workspace-a", "first"),
            ("workspace-b", "fallback"),
            ("workspace-c", "third"),
        ],
        false,
    );
}
