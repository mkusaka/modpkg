//! Local-only HTTP/3 experiment. No production feature flag or request retry policy.
use bytes::{Buf, Bytes};
use modpkg_config::Config;
use modpkg_npm_registry_fetch::get_with_cacheability;
use quinn::{
    Endpoint,
    crypto::rustls::{HandshakeData, QuicClientConfig},
};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use serde_json::json;
use std::{
    env, fs, io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{runtime::Builder, time::timeout};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;
const LIMIT: Duration = Duration::from_secs(5);
const PROBE: Duration = Duration::from_millis(75);

fn uri(port: u16) -> String {
    format!("https://{HOST}:{port}/fixture")
}

fn config(ca: &str) -> Result<Config> {
    let cwd = env::current_dir()?;
    let home = cwd.display().to_string();
    let vars = [("HOME".into(), home.clone()), ("PREFIX".into(), home)].into();
    let options = [
        ("cafile".into(), cwd.join(ca).display().to_string()),
        ("fetch-timeout".into(), LIMIT.as_millis().to_string()),
        ("fetch-retries".into(), "0".into()),
    ]
    .into();
    Config::load_from(&cwd, &vars, &options, None).map_err(|err| format!("{err:?}").into())
}

fn tcp(port: u16, config: &Config, expected: &[u8]) -> Result<()> {
    let (bytes, cacheable) = get_with_cacheability(&uri(port), config)?;
    assert!(!cacheable, "no-store response marked cacheable");
    assert_eq!(bytes.len(), expected.len());
    assert!(bytes == expected, "registry response mismatch");
    Ok(())
}

fn endpoint(ca: &str) -> Result<Endpoint> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(ca)?)?;
    let mut tls =
        ClientConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let mut endpoint = Endpoint::client((HOST, 0).into())?;
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(
        QuicClientConfig::try_from(tls)?,
    )));
    Ok(endpoint)
}

struct Session {
    endpoint: Endpoint,
    sender: h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>,
    driver: tokio::task::JoinHandle<()>,
    port: u16,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.endpoint.close(0u32.into(), b"done");
        self.driver.abort();
    }
}

impl Session {
    async fn open(port: u16, ca: &str) -> Result<Self> {
        let endpoint = endpoint(ca)?;
        let peer: SocketAddr = (HOST, port).into();
        let connection = endpoint.connect(peer, "127.0.0.1")?.await?;
        assert_eq!(connection.remote_address(), peer);
        let info = connection
            .handshake_data()
            .ok_or("missing TLS handshake")?
            .downcast::<HandshakeData>()
            .map_err(|_| "unexpected TLS backend")?;
        assert_eq!(info.protocol.as_deref(), Some(&b"h3"[..]));
        let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(connection)).await?;
        let driver = tokio::spawn(async move {
            driver.wait_idle().await;
        });
        Ok(Self {
            endpoint,
            sender,
            driver,
            port,
        })
    }

    async fn get(&mut self, expected: &[u8]) -> Result<()> {
        let request = http::Request::get(uri(self.port)).body(())?;
        let mut stream = self.sender.send_request(request).await?;
        stream.finish().await?;
        let response = stream.recv_response().await?;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["content-type"], "application/json");
        assert!(!response.headers().contains_key("content-encoding"));
        let mut body = Vec::with_capacity(expected.len());
        while let Some(mut frame) = stream.recv_data().await? {
            let n = frame.remaining();
            assert!(
                n <= expected.len() - body.len(),
                "oversized HTTP/3 response"
            );
            body.extend_from_slice(&frame.copy_to_bytes(n));
        }
        assert!(body == expected, "HTTP/3 payload mismatch");
        Ok(())
    }
}

// This listener deliberately drops QUIC. Only a pre-request handshake
// timeout with a confirmed datagram permits the following TCP control.
async fn dropped_udp(port: u16) -> Result<()> {
    let sink = UdpSocket::bind((HOST, port))?;
    sink.set_nonblocking(true)?;
    let endpoint = endpoint("ca.pem")?;
    let local = endpoint.local_addr()?;
    let connecting = endpoint.connect((HOST, port).into(), "127.0.0.1")?;
    if timeout(PROBE, connecting).await.is_ok() {
        return Err("expected a QUIC handshake timeout".into());
    }
    let (count, peer) = sink.recv_from(&mut [0; 2048])?;
    assert_eq!(peer, local);
    assert!(count >= 1200);
    Ok(())
}

fn main() -> Result<()> {
    let args = env::args()
        .skip(1)
        .map(|arg| arg.parse::<u16>())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let [port, tcp_only, runs] = args[..] else {
        return Err("expected loopback port, TCP-only port, runs".into());
    };
    if port == tcp_only || port == 0 || tcp_only == 0 || !(1..=100).contains(&runs) {
        return Err(io::Error::other("invalid benchmark arguments").into());
    }
    let expected = fs::read("public/fixture")?;
    let runtime = Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let warm_tcp = config("ca.pem")?;
    // Warm the server and establish exactly one pooled connection per client.
    tcp(port, &warm_tcp, &expected)?;
    let mut warm_h3 = runtime.block_on(async {
        timeout(LIMIT, async {
            let mut session = Session::open(port, "ca.pem").await?;
            session.get(&expected).await?;
            Result::Ok(session)
        })
        .await?
    })?;
    // Both clients must refuse a valid certificate from an untrusted CA.
    assert!(tcp(port, &config("other.pem")?, &expected).is_err());
    runtime.block_on(async {
        assert!(
            timeout(LIMIT, Session::open(port, "other.pem"))
                .await?
                .is_err()
        );
        Result::Ok(())
    })?;
    let mut rows = Vec::new();
    for trial in 0..runs {
        for mode in ["fresh", "pooled", "tcp-only"] {
            for candidate in [trial % 2 == 1, trial % 2 == 0] {
                let fresh = config("ca.pem")?;
                let start = Instant::now();
                match (mode, candidate) {
                    ("fresh", true) => runtime.block_on(async {
                        timeout(LIMIT, async {
                            Session::open(port, "ca.pem").await?.get(&expected).await
                        })
                        .await?
                    })?,
                    ("pooled", true) => {
                        runtime.block_on(async { timeout(LIMIT, warm_h3.get(&expected)).await? })?
                    }
                    ("tcp-only", probe) => {
                        if probe {
                            runtime.block_on(dropped_udp(tcp_only))?;
                        }
                        tcp(tcp_only, &fresh, &expected)?;
                    }
                    _ => tcp(
                        port,
                        if mode == "pooled" { &warm_tcp } else { &fresh },
                        &expected,
                    )?,
                }
                let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                rows.push(json!({
                    "trial": trial, "mode": mode, "candidate": candidate, "total_ms": elapsed
                }));
            }
        }
    }
    println!(
        "{}",
        json!({"samples": rows, "probe_ms": PROBE.as_millis()})
    );
    Ok(())
}
