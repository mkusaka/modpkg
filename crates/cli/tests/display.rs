//! Ported from npm/cli test/lib/utils/display.js.
use modpkg_cli::display::Display;
use serde_json::json;
use std::io;

type Terminal = Display<Vec<u8>, Vec<u8>>;

fn loaded(level: &str) -> Terminal {
    let mut display = Display::new(Vec::new(), Vec::new());
    display.load("mod", level, false).unwrap();
    display
}

fn logs(display: &Terminal) -> &str {
    std::str::from_utf8(&display.stderr).unwrap()
}

#[test]
fn clean_logs() {
    let mut d = loaded("silly");
    d.log("error", "", "test\x00message").unwrap();
    let url = "https://registry.npmjs.org/-/user/token/npm_";
    let message = format!("fetch DELETE 200 {url}{} 477ms", "0".repeat(36));
    d.log("info", "", &message).unwrap();
    let expected = format!("mod error test^@message\nmod info fetch DELETE 200 {url}*** 477ms\n");
    assert_eq!(logs(&d), expected);
}

#[test]
fn abbreviated_resolution() {
    let mut d = loaded("silly");
    let conflict = json!({"some":"object"});
    d.warn_resolve("hello", &conflict, |value, color, depth| {
        assert_eq!(value, &conflict);
        assert!(!color);
        assert_eq!(depth, 2);
        "EXPLAIN".into()
    })
    .unwrap();
    assert_eq!(logs(&d), "mod warn ERESOLVE hello\nmod warn EXPLAIN\n");
}

#[test]
fn paused_output() {
    let mut d = Display::new(Vec::new(), Vec::new());
    d.output("buffer", "Message 1").unwrap();
    d.output("standard", "Message 2").unwrap();
    assert!(d.stdout.is_empty());
    d.load("mod", "silly", false).unwrap();
    assert_eq!(d.stdout, b"Message 1\nMessage 2\n");
    d.flush().unwrap();
    assert_eq!(d.stdout, b"Message 1\nMessage 2\n");
}

#[test]
fn incorrect_levels() {
    let mut d = loaded("silly");
    d.output("not a real level", "ignored").unwrap();
    assert!(d.stdout.is_empty());
    assert!(d.stderr.is_empty());
}

#[test]
fn notices_per_command() {
    let message = "This is a duplicate notice";
    let mut d = loaded("notice");
    for _ in 0..3 {
        d.log("notice", "", message).unwrap();
    }
    assert_eq!(logs(&d), "mod notice This is a duplicate notice\n");
    d.log("notice", "", "This is a different notice").unwrap();
    assert_eq!(logs(&d).lines().count(), 2);
    d.log("notice", "title", message).unwrap();
    d.log("notice", "", message).unwrap();
    assert_eq!(
        logs(&d),
        concat!(
            "mod notice This is a duplicate notice\n",
            "mod notice This is a different notice\n",
            "mod notice title This is a duplicate notice\n"
        )
    );
    drop(d);
    let mut next = loaded("notice");
    next.log("notice", "", message).unwrap();
    assert_eq!(logs(&next), "mod notice This is a duplicate notice\n");
}

#[test]
fn verbose_notices() {
    let mut d = loaded("verbose");
    for _ in 0..3 {
        d.log("notice", "", "Repeated notice").unwrap();
    }
    assert_eq!(logs(&d), "mod notice Repeated notice\n".repeat(3));
}

#[test]
fn color_only_styles_log_prefix() {
    let mut d = Display::new(Vec::new(), Vec::new());
    d.log("warn", "title", "message").unwrap();
    assert!(d.stderr.is_empty());
    d.load("mod", "warn", true).unwrap();
    d.log("info", "", "hidden").unwrap();
    d.output("standard", "output").unwrap();
    assert_eq!(
        logs(&d),
        "\x1b[1mmod\x1b[22m \x1b[33mwarn\x1b[39m \x1b[94mtitle\x1b[39m message\n"
    );
    assert_eq!(d.stdout, b"output\n");
}

#[test]
fn regular_prompt() {
    let mut d = loaded("silly");
    let result = d
        .read(None, |display| {
            display.log("error", "", "during input")?;
            display.output("standard", "during input")?;
            assert!(display.stdout.is_empty());
            assert!(display.stderr.is_empty());
            Ok("user-input")
        })
        .unwrap();
    assert_eq!(result, "user-input");
    assert_eq!(logs(&d), "mod error during input\n");
    assert_eq!(d.stdout, b"during input\n");
}

#[test]
fn silent_prompt() {
    let mut d = loaded("silly");
    let result = d.read(Some(true), |_| Ok("secret-password")).unwrap();
    assert_eq!(result, "secret-password");
    assert_eq!(d.stdout, b"\n");
    assert!(d.stderr.is_empty());
}

#[test]
fn prompt_metadata() {
    let mut d = loaded("silly");
    for silent in [Some(false), None, Some(true)] {
        assert_eq!(d.read(silent, |_| Ok("result")).unwrap(), "result");
    }
    assert_eq!(d.stdout, b"\n");
    let cancelled = d.read::<()>(None, |_| Err(io::ErrorKind::Interrupted.into()));
    assert_eq!(cancelled.unwrap_err().kind(), io::ErrorKind::Interrupted);
    d.output("standard", "resumed").unwrap();
    assert_eq!(d.stdout, b"\n\nresumed\n");
}
