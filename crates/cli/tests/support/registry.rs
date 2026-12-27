//! Record a fixed sequence of requests against a disposable HTTP registry.
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

/// Missing requests and incomplete HTTP messages must fail locally even
/// when the client exits early. macOS can inherit the nonblocking mode.
pub fn accept(listener: &TcpListener) -> std::net::TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "missing loopback request");
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("accept loopback request: {err}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    let timeout = Some(Duration::from_secs(4));
    stream.set_read_timeout(timeout).unwrap();
    stream.set_write_timeout(timeout).unwrap();
    stream
}

pub fn serve(
    listener: TcpListener,
    replies: Vec<(&'static str, Value)>,
) -> thread::JoinHandle<Vec<(String, Value)>> {
    thread::spawn(move || {
        let mut requests = vec![];
        for (status, reply) in replies {
            let mut reader = BufReader::new(accept(&listener));
            let mut head = String::new();
            reader.read_line(&mut head).unwrap();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                let line = line.to_ascii_lowercase();
                assert!(!line.starts_with("authorization:") && !line.starts_with("npm-otp:"));
                if let Some(value) = line.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap()
                }
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            let data = if length == 0 {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            };
            let body = reply.to_string();
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            requests.push((
                head.trim_end()
                    .strip_suffix(" HTTP/1.1")
                    .unwrap()
                    .to_owned(),
                data,
            ));
        }
        requests
    })
}
