//! Exercise the actual verified HTTP reader, content cache and idle pool.
//! Count requests and TCP connections rather than inferring reuse from time.
use modpkg_config::Config;
use modpkg_pacote::remote::verified_registry;
use modpkg_ssri::from_data;
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Barrier, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const BODY: &[u8] = include_bytes!("fixtures/abbrev-1.1.1.tgz");

fn config(root: &Path, offline: bool) -> Config {
    let path = root.display().to_string();
    let env = [("HOME".into(), path.clone()), ("PREFIX".into(), path)];
    let opts = [
        ("cache".into(), root.join("cache").display().to_string()),
        ("offline".into(), offline.to_string()),
        ("fetch-retries".into(), "0".into()),
        ("fetch-timeout".into(), "5000".into()),
    ];
    Config::load_from(root, &env.into(), &opts.into(), None).unwrap()
}

fn serve(stream: TcpStream, id: usize, events: &Mutex<Vec<(usize, String)>>, done: &AtomicBool) {
    use std::io::ErrorKind::{TimedOut, WouldBlock};

    // On Windows, shutdown from another thread may leave a blocking read
    // pending until the peer's keep-alive timer expires. Poll only for teardown.
    stream
        .set_read_timeout(Some(Duration::from_millis(250)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let next_line = |reader: &mut BufReader<TcpStream>, line: &mut String| {
        line.clear();
        while !done.load(Ordering::Acquire) {
            match reader.read_line(line) {
                Ok(n) => return n != 0,
                Err(e) if matches!(e.kind(), WouldBlock | TimedOut) => continue,
                Err(_) => return false,
            }
        }
        false
    };
    while next_line(&mut reader, &mut line) {
        let path = line.split_whitespace().nth(1).unwrap().to_owned();
        loop {
            assert!(next_line(&mut reader, &mut line));
            if line == "\r\n" {
                break;
            }
        }
        let close = path == "/close";
        let body = if path == "/bad" { &b"bad"[..] } else { BODY };
        events.lock().unwrap().push((id, path));
        let socket = reader.get_mut();
        let connection = if close { "close" } else { "keep-alive" };
        let size = body.len();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: {connection}\r\n\r\n"
        )
        .unwrap();
        socket.write_all(body).unwrap();
        if close {
            break;
        }
    }
}

fn trace(check: impl FnOnce(&str)) -> Vec<(usize, String)> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let done = AtomicBool::new(false);
    let events = Mutex::new(Vec::new());
    let log = &events;
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            let done = &done;
            for (id, stream) in listener.incoming().enumerate() {
                let stream = stream.unwrap();
                if done.load(Ordering::Acquire) {
                    break;
                }
                scope.spawn(move || serve(stream, id, log, done));
            }
        });
        // Always release accept and all keep-alive readers, even on failure.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check(&format!("http://{addr}/"));
        }));
        done.store(true, Ordering::Release);
        TcpStream::connect(addr).unwrap();
        result
    });
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
    events.into_inner().unwrap()
}

#[test]
fn cloned_sessions_reuse_connections_until_a_server_close() {
    let root = tempfile::tempdir().unwrap();
    let first = config(root.path(), false);
    let second = config(root.path(), false);
    let events = trace(|registry| {
        let fetch = |cfg: &Config, path: &str| {
            let url = format!("{registry}{path}");
            let data = modpkg_npm_registry_fetch::get_with_config(&url, cfg).unwrap();
            assert_eq!(data, BODY);
        };
        fetch(&first, "one");
        fetch(&first.clone(), "two");
        fetch(&second, "three");
        fetch(&first, "close");
        fetch(&first, "four");
    });
    assert_eq!(
        events,
        [
            (0, "/one".into()),
            (0, "/two".into()),
            (1, "/three".into()),
            (0, "/close".into()),
            (2, "/four".into()),
        ]
    );
}

#[test]
fn verified_aliases_share_only_successful_downloads_in_one_cache() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let cfg = config(root.path(), false);
    let pin = from_data(BODY, "sha512").unwrap().to_string();
    let weak = from_data(BODY, "sha256").unwrap();
    let mixed = format!("{weak} {pin}?alias");
    let events = trace(|registry| {
        let bad = format!("{registry}bad");
        let good = format!("{registry}good");
        let Err(error) = verified_registry(&cfg, registry, &bad, &pin) else {
            panic!("corrupt response was accepted");
        };
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        let read = |cfg: &Config, sri: &str| {
            let data = verified_registry(cfg, registry, &good, sri).unwrap();
            assert_eq!(data.as_slice(), Some(BODY));
        };
        let gate = Barrier::new(4);
        thread::scope(|scope| {
            for sri in [&pin, &mixed, &pin, &mixed] {
                let gate = &gate;
                let cfg = &cfg;
                scope.spawn(move || {
                    gate.wait();
                    read(cfg, sri);
                });
            }
        });
        read(&config(root.path(), true), &pin);
        read(&config(other.path(), false), &mixed);
    });
    // The transport may retire the socket after an integrity failure.
    let paths: Vec<_> = events.iter().map(|(_, path)| path.as_str()).collect();
    assert_eq!(paths, ["/bad", "/good", "/good"]);
    assert_ne!(events[1].0, events[2].0);
}
