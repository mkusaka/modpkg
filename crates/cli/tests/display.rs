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

#[test]
fn progress() {
    use std::time::Duration;
    let mut d = Display::new(Vec::new(), Vec::new());
    d.load("", "error", false).unwrap();
    let frame = |d: &Terminal, ms| d.progress_frame(Duration::from_millis(ms), false);
    assert_eq!(frame(&d, 199), None);
    d.log("error", "", "before input").unwrap();
    d.output("standard", "before input").unwrap();
    d.read(None, |d| {
        assert_eq!(frame(d, 200), None);
        d.log("error", "", "during input")?;
        d.output("standard", "during input")
    })
    .unwrap();
    let frames: String = (200..1000)
        .step_by(130)
        .filter_map(|ms| frame(&d, ms))
        .collect();
    assert_eq!(frames, "-\\|/-\\|");
    d.log("error", "", "after input").unwrap();
    d.output("standard", "after input").unwrap();
    assert_eq!(
        logs(&d),
        "error before input\nerror during input\nerror after input\n"
    );
    assert_eq!(d.stdout, b"before input\nduring input\nafter input\n");
}

#[test]
fn failed_inspection() {
    let mut d = loaded("silly");
    let mut count = 0;
    let mut errors = Vec::new();
    d.log_inspected(
        "error",
        "woah",
        || {
            count += 1;
            Err(io::Error::other(format!("Crashed {count}")))
        },
        |msg, first, second| {
            errors.push([msg.to_string(), first.to_string(), second.to_string()]);
        },
    )
    .unwrap();
    assert_eq!(logs(&d), "");
    assert_eq!(errors.len(), 1);
    let expected = ["attempt to log crashed", "Crashed 1", "Crashed 2"];
    assert_eq!(errors[0], expected);
}

#[test]
fn cleaned_values() {
    use modpkg_cli::display::inspect;
    struct Custom(String);
    impl std::fmt::Display for Custom {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    let mut d = loaded("silly");
    for (input, expected) in [
        ("🚀", "🚀"),
        ("hello\x00world", "hello^@world"),
        ("hello\x07world", "hello^Gworld"),
        ("hello\x1bworld", "hello^[world"),
        ("hello\x1eworld", "hello^^world"),
        ("hello\x1fworld", "hello^_world"),
        ("hello\x7fworld", "hello^?world"),
        ("hello\u{80}world", "hello^@world"),
        ("hello\u{87}world", "hello^Gworld"),
        ("hello\u{9e}world", "hello^^world"),
        ("hello\u{9f}world", "hello^_world"),
        ("hello\tworld", "hello\tworld"),
        ("hello\nworld", "hello\nworld"),
        ("hello\x0bworld", "hello\x0bworld"),
        ("hello\rworld", "hello\rworld"),
        ("hello\x1b[38;5;254mworld", "hello\x1b[38;5;254mworld"),
        ("hello\x1b[mworld", "hello\x1b[mworld"),
        ("hello\x1b[2Aworld", "hello^[[2Aworld"),
        ("hello\u{9b}[2Aworld", "hello^[[2Aworld"),
        (
            "hello\u{9d}echo goodbye\u{9c}world",
            "hello^]echo goodbye^\\world",
        ),
        ("hello\u{c2}\u{9b}world", "hello\u{c2}^[world"),
    ] {
        d.standard(input).unwrap();
        assert_eq!(d.stdout, format!("{expected}\n").as_bytes());
        d.stdout.clear();
    }
    for (input, expected) in [
        (inspect(Some(&json!(477))), "477"),
        (inspect(Some(&json!(null))), "null"),
        (f64::NAN.to_string(), "NaN"),
        (inspect(Some(&json!(true))), "true"),
        (inspect(None), "undefined"),
        (
            inspect(Some(&json!({"test":"object"}))),
            "{ test: 'object' }",
        ),
        (
            inspect(Some(&json!({"custom":"rend\x00ering"}))),
            "{ custom: 'rend\\x00ering' }",
        ),
        ("custom\x00rendering".into(), "custom^@rendering"),
    ] {
        d.standard(&input).unwrap();
        d.standard(Custom(input)).unwrap();
        assert_eq!(d.stdout, format!("{expected}\n{expected}\n").as_bytes());
        d.stdout.clear();
    }
}

#[test]
fn json_redaction() {
    let mut d = loaded("silly");
    let id = "550e8400-e29b-41d4-a716-446655440000";
    let value = json!({"url":"https://registry.npmjs.org/", "id":id});
    d.buffer_json(&value).unwrap();
    assert!(d.stdout.is_empty());
    d.flush().unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&d.stdout).unwrap();
    let expected = json!({"url":"https://registry.npmjs.org/", "id":"***"});
    assert_eq!(parsed, expected);
    d.stdout.clear();
    d.standard(serde_json::to_string_pretty(&value).unwrap())
        .unwrap();
    let inline: serde_json::Value = serde_json::from_slice(&d.stdout).unwrap();
    assert_eq!(inline, value);
}
