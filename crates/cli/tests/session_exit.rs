//! npm/cli test/lib/cli/exit-handler.js. Use a disposable programmatic
//! session instead of process-wide event listeners or an actual process exit.
use modpkg_cli::{
    entry::{CommandFailure, SessionExit},
    npm::Npm,
    update_notifier::{Check, Notification},
};
use modpkg_config::ConfigLoader;
use std::{collections::BTreeMap, io, path::Path};

fn session(level: Option<&str>) -> Npm {
    let root = tempfile::tempdir().unwrap();
    let mut config = ConfigLoader::from_process().unwrap();
    config.cwd = root.path().join("project");
    config.env = BTreeMap::from([
        ("HOME".into(), root.path().display().to_string()),
        ("PREFIX".into(), root.path().display().to_string()),
    ]);
    let mut npm = Npm::new(config);
    if let Some(value) = level {
        let options = BTreeMap::from([("loglevel".into(), value.into())]);
        npm.load(&options, |_, _| {}).unwrap();
    }
    npm
}

fn unexpected(npm: Option<Npm>, status: Option<i32>) -> (i32, String) {
    let mut stderr = Vec::new();
    let exit = SessionExit::new(npm, io::sink(), &mut stderr).unwrap();
    let code = exit.unexpected(status).unwrap();
    (code, String::from_utf8(stderr).unwrap())
}

#[test]
fn silent_unexpected() {
    let (code, err) = unexpected(Some(session(Some("silent"))), Some(0));
    assert_eq!(code, 1);
    assert_eq!(err, "\n");
}

#[test]
fn notice_unexpected() {
    let (code, err) = unexpected(Some(session(Some("notice"))), Some(2));
    assert_eq!(code, 2);
    assert!(err.starts_with("mod error Exit handler never called!\n"));
    assert!(err.contains("mod error This is an error with mod itself."));
    assert_eq!(err.lines().count(), 2);
}

#[test]
fn missing_status() {
    let (code, err) = unexpected(Some(session(Some("notice"))), None);
    assert_eq!(code, 1);
    assert!(err.contains("Exit handler never called!"));
}

#[test]
fn unexpected_before_init() {
    let (code, err) = unexpected(None, Some(1));
    assert_eq!(code, 1);
    assert_eq!(err, "Error: Process exited unexpectedly with code: 1\n");
}

fn finish(npm: Option<Npm>, result: Result<(), CommandFailure>) -> (i32, String) {
    let mut stderr = Vec::new();
    let exit = SessionExit::new(npm, io::sink(), &mut stderr).unwrap();
    let code = exit.finish(result).unwrap();
    (code, String::from_utf8(stderr).unwrap())
}

#[test]
fn no_session() {
    let (code, err) = finish(None, Ok(()));
    assert_eq!(code, 1);
    assert_eq!(err, "Exit prior to setting npm in exit handler\n");
}

#[test]
fn prior_error() {
    let cause = io::Error::other("something happened");
    let (code, err) = finish(None, Err(cause.into()));
    assert_eq!(code, 1);
    assert_eq!(
        err,
        "Exit prior to setting npm in exit handler: something happened\n"
    );
}

#[test]
fn message_without_stack() {
    let (code, err) = finish(None, Err(CommandFailure::new("something happened")));
    assert_eq!(code, 1);
    assert_eq!(
        err,
        "Exit prior to setting npm in exit handler: something happened\n"
    );
}

#[test]
fn prior_errno() {
    let mut error = CommandFailure::new("Error with no stack");
    error.errno = Some(127);
    let (code, err) = finish(None, Err(error));
    assert_eq!(code, 127);
    assert_eq!(
        err,
        "Exit prior to setting npm in exit handler: Error with no stack\n"
    );
}

#[test]
fn config_not_ready() {
    let (code, err) = finish(Some(session(None)), Ok(()));
    assert_eq!(code, 1);
    assert_eq!(
        err,
        "Exit prior to config file resolving: call config.load() before reading values\n"
    );
}

#[test]
fn buffered_text() {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = SessionExit::new(Some(session(Some("notice"))), &mut out, &mut err).unwrap();
    let code = exit
        .execute("root", |command, _, display| {
            assert_eq!(command, "root");
            display.output("buffer", "output_data")?;
            display.output("buffer", "more_data")?;
            Err(CommandFailure::new("Error: EBADTHING Something happened"))
        })
        .unwrap();
    assert_eq!(code, 1);
    assert_eq!(out, b"output_data\nmore_data\n");
    let error = String::from_utf8(err).unwrap();
    assert!(error.contains("mod error code EBADTHING"));
}

#[test]
fn errno_status() {
    let mut failure = CommandFailure::new("Error with errno");
    failure.errno = Some(127);
    let (status, log) = finish(Some(session(Some("notice"))), Err(failure));
    assert_eq!(status, 127);
    assert!(log.contains("mod error errno 127"));
}

#[test]
fn numeric_status() {
    let mut failure = CommandFailure::new("Error with code type number");
    failure.code = Some(404);
    let (status, log) = finish(Some(session(Some("notice"))), Err(failure));
    assert_eq!(status, 404);
    assert!(log.contains("mod error code 404"));
}

#[test]
fn no_private_payload_in_prior_error() {
    let failure = CommandFailure::new("https://user:private@example.invalid/\x07");
    let (_, err) = finish(None, Err(failure));
    assert!(err.contains("user:***@example.invalid/^G"));
    assert!(!err.contains("private"));
}

#[test]
fn non_error_object() {
    let error = CommandFailure::rejection("ESOMETHING", "foo bar");
    let (status, log) = finish(Some(session(Some("notice"))), Err(error));
    assert_eq!(status, 1);
    assert_eq!(
        log,
        "mod error weird error { code: 'ESOMETHING', message: 'foo bar' }\n"
    );
}

fn notification(root: &Path, level: &str) -> Notification {
    let env = BTreeMap::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.join("prefix").display().to_string()),
    ]);
    let options = BTreeMap::from([
        ("cache".into(), root.join(".npm").display().to_string()),
        ("loglevel".into(), level.to_owned()),
    ]);
    let config = modpkg_config::Config::load_from(root, &env, &options, None).unwrap();
    let check = Check {
        version: "124.0.0-beta.0",
        node: "v24.24.0",
        command: "help",
        ci: false,
        argv: &[],
    };
    let data = include_str!("fixtures/update-npm.json");
    check
        .check(&config, |_| Some(serde_json::from_str(data).unwrap()))
        .unwrap()
}

#[test]
fn interrupted_prompt() {
    let root = tempfile::tempdir().unwrap();
    let notice = notification(root.path(), "error");
    let expected = notice.message().to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(tx.send(Some(notice)).is_ok());
    let mut err = Vec::new();
    let mut exit = SessionExit::new(Some(session(Some("error"))), io::sink(), &mut err).unwrap();
    exit.pending = Some(rx);
    let status = exit
        .execute("edit", |_, _, display| {
            display.read(None, |display| {
                display.log("error", "editor", "paused")?;
                Err::<(), _>(io::Error::new(
                    io::ErrorKind::NotFound,
                    "ENOENT: editor could not start",
                ))
            })?;
            Ok(())
        })
        .unwrap();
    assert_eq!(status, 1);
    let log = String::from_utf8(err).unwrap();
    assert!(log.contains("mod error editor paused"));
    assert!(log.contains(&expected));
    assert!(log.contains("editor could not start"));
    assert!(
        root.path()
            .join(".npm/_update-notifier-last-checked")
            .exists()
    );
}

fn report(directory: &Path) -> (i32, String) {
    let error = CommandFailure::new("Error message").report(
        directory,
        "error-file.txt",
        "# error file content\nhttps://user:private@example.invalid/",
    );
    finish(Some(session(Some("notice"))), Err(error))
}

#[test]
fn report_file() {
    let root = tempfile::tempdir().unwrap();
    let logs = root.path().join("_logs");
    std::fs::create_dir(&logs).unwrap();
    let (status, log) = report(&logs);
    assert_eq!(status, 1);
    assert!(log.contains("Error message"));
    assert!(log.contains("For a full report see:\n"));
    let path = std::fs::read_dir(logs)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(path.to_string_lossy().ends_with("-error-file.txt"));
    assert!(log.contains(&path.display().to_string()));
    let body = std::fs::read_to_string(path).unwrap();
    assert!(body.contains("Log files:"));
    assert!(body.contains("# error file content"));
    assert!(!body.contains("private"));
}

#[test]
fn report_error() {
    let root = tempfile::tempdir().unwrap();
    let logs = root.path().join("LOGS_DIR");
    std::fs::write(&logs, b"existing").unwrap();
    let (status, log) = report(&logs);
    assert_eq!(status, 1);
    assert!(log.contains("mod warn Could not write error message to error-file.txt: error"));
    assert!(!log.contains("private"));
    assert_eq!(std::fs::read(&logs).unwrap(), b"existing");
}

#[test]
fn error_properties() {
    let keys = ["code", "syscall", "file", "path", "dest", "errno"];
    let mut error = CommandFailure::new("Error with code type number");
    for key in keys {
        error = error.property(key, &format!("{key}-hey"));
    }
    let (status, log) = finish(Some(session(Some("notice"))), Err(error));
    assert_eq!(status, 1);
    for key in keys {
        assert!(log.contains(&format!("mod error {key} {key}-hey")));
    }
}

#[test]
fn verbose_properties() {
    let keys = ["type", "stack", "pkgid"];
    let mut error = CommandFailure::new("Error with code type number")
        .property("argv", "private")
        .property("stack", "private\ntrace")
        .property("pkgid", "https://host.invalid/?token=private");
    for key in keys {
        error = error.property(key, &format!("{key}-https://user:pass@registry.npmjs.org/"));
    }
    let (status, log) = finish(Some(session(Some("verbose"))), Err(error));
    assert_eq!(status, 1);
    for key in keys {
        assert!(log.contains(&format!(
            "mod verbose {key} {key}-https://user:***@registry.npmjs.org/"
        )));
    }
    assert!(!log.contains("pass"));
    assert!(!log.contains("private"));
}

// npm/cli test/lib/cli/exit-handler.js:301
#[test]
fn webauth_json_error() {
    let auth = "https://registry.npmjs.org/-/auth/login/abc123";
    let done = "https://registry.npmjs.org/-/auth/done/abc123";
    let mut npm = session(None);
    let options = BTreeMap::from([("json".into(), "true".into())]);
    npm.load(&options, |_, _| {}).unwrap();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = SessionExit::new(Some(npm), &mut stdout, &mut stderr).unwrap();
    let failure = CommandFailure::webauth(auth, done).unwrap();
    assert!(!format!("{failure:?}").contains("abc123"));
    assert_eq!(exit.finish(Err(failure)).unwrap(), 1);
    let output: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(
        output["error"],
        serde_json::json!({
            "code": "EOTP",
            "summary": "This operation requires a one-time password.",
            "detail": concat!(
                "Open this URL in your browser to authenticate:\n",
                "  https://registry.npmjs.org/-/auth/login/abc123\n\n",
                "After authenticating, your token can be retrieved from:\n",
                "  https://registry.npmjs.org/-/auth/done/abc123"
            ),
            "authUrl": auth,
            "doneUrl": done,
        })
    );
    assert!(!String::from_utf8(stderr).unwrap().contains("abc123"));
}

#[test]
fn webauth_fields_stay_out_of_plain_output() {
    let auth = "https://registry.example/login/abc123";
    let done = "https://registry.example/done/abc123";
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let npm = session(Some("notice"));
    let exit = SessionExit::new(Some(npm), &mut stdout, &mut stderr).unwrap();
    let failure = CommandFailure::webauth(auth, done).unwrap();
    assert_eq!(exit.finish(Err(failure)).unwrap(), 1);
    assert!(stdout.is_empty());
    assert!(!String::from_utf8(stderr).unwrap().contains("abc123"));
    for invalid in [
        "https://user:pass@registry.example/",
        "https://registry.example/?secret=abc123",
        "file:///tmp/private",
    ] {
        assert!(CommandFailure::webauth(invalid, done).is_err());
        assert!(CommandFailure::webauth(auth, invalid).is_err());
    }
}
