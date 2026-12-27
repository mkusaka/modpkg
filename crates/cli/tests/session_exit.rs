//! npm/cli test/lib/cli/exit-handler.js. Use a disposable programmatic
//! session instead of process-wide event listeners or an actual process exit.
use modpkg_cli::{
    entry::{CommandFailure, SessionExit},
    npm::Npm,
};
use modpkg_config::ConfigLoader;
use std::{collections::BTreeMap, io};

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
