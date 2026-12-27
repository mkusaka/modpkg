//! npm/pacote v22.0.1 test/fetcher.js:485 and test/bin.js:30 (ISC).
use modpkg_npm_package_arg::npa;
use modpkg_pacote::{
    Fetcher, FileFetcher,
    fetcher::{FetchSource, FetcherBase, InstallOptions},
};
use std::process::Command;

#[test]
fn various_projectiles() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let spec = npa("foo", cwd).unwrap();
    assert!(matches!(
        FetcherBase::new(&spec, cwd, None),
        Err(message) if message == "options object is required"
    ));
    let mut base = FetcherBase::new(&spec, cwd, Some(InstallOptions::default())).unwrap();
    let expected = "not implemented in this fetcher type: FetcherBase";
    assert_eq!(base.resolve().unwrap_err(), expected);
    base.resolved = Some("fooblz".into());
    assert_eq!(base.resolve().unwrap(), "fooblz");
    let target = cwd.join("target");
    assert_eq!(base.extract(&target).unwrap_err(), expected);
    assert_eq!(base.manifest().unwrap_err(), expected);
    assert_eq!(base.packument("latest").unwrap_err(), expected);
    assert_eq!(base.tarball().unwrap_err(), expected);
    assert!(!target.exists());

    let tagged = npa("foo@bar", cwd).unwrap();
    assert!(matches!(
        Fetcher::get_preparsed(&tagged, "blerg"),
        Err(message) if message == "Unknown spec type: blerg"
    ));
    assert!(matches!(
        Fetcher::get_preparsed(&tagged, "tag"),
        Ok(Fetcher::Registry(_))
    ));
    assert!(matches!(
        Fetcher::get_preparsed(&tagged, "file"),
        Err(message) if message == "Wrong spec type (file) for parsed tag request"
    ));
    struct KidFetcher;
    impl FetchSource for KidFetcher {
        const NAME: &'static str = "KidFetcher";
        const TYPES: &'static [&'static str] = &["kid"];
    }
    assert_eq!(
        KidFetcher::check_type(&spec).unwrap_err(),
        "Wrong spec type (range) for KidFetcher. Supported types: kid"
    );
    assert_eq!(
        FileFetcher::check_type(&spec).unwrap_err(),
        "Wrong spec type (range) for FileFetcher. Supported types: file"
    );
}

#[test]
fn running_bin_runs_main_file() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_modpkg-pacote"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap()
    };
    // Independent upstream TAP snapshot, normalized as in cleanSnapshot.
    let expected = include_str!("fixtures/pacote-help.txt")
        .replace("\r\n", "\n")
        .replace("{VERSION}", env!("CARGO_PKG_VERSION"));
    for flag in ["-h", "--help"] {
        let output = run(&[flag]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{expected}\n")
        );
    }
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}
