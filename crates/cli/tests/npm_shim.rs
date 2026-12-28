//! npm/cli test/bin/npm-shim.js (ISC), using registered native handlers.
use modpkg_cli::entry::shim::{Bin, Call, Host, configured_prefix};
use std::{cell::Cell, ffi::OsString, fs, path::Path};

fn literal_args() -> Vec<String> {
    ["install", "--save-dev", "a b", ""]
        .map(String::from)
        .into()
}

fn cli_path(bin: Bin) -> &'static str {
    match bin {
        Bin::Npm => "npm-cli.js",
        Bin::Npx => "npx-cli.js",
    }
}

fn check(bin: Bin, global: bool) {
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("global prefix");
    let bundled = temp.path().join("bundled/bin");
    fs::create_dir(&prefix).unwrap();
    let script = cli_path(bin);
    let directory = prefix.join("node_modules/npm/bin");
    let entry = directory.join(script);
    let expected = if global {
        entry.clone()
    } else {
        bundled.join(script)
    };
    let calls = Cell::new(0);
    let observe = |call: Call| {
        calls.set(calls.get() + 1);
        assert_eq!(call.bin, bin);
        let mut argv = vec![OsString::from("node"), expected.clone().into_os_string()];
        argv.extend(literal_args().into_iter().map(OsString::from));
        let seen: Vec<_> = call.argv().map(OsString::from).collect();
        assert_eq!(seen, argv);
        let native = call.into_native();
        assert!(native.warnings.is_empty());
        match bin {
            Bin::Npm => assert_eq!(native.argv, literal_args()),
            Bin::Npx => assert_eq!(
                native.argv,
                ["exec", "--", "install", "--save-dev", "a b", ""]
            ),
        }
        0
    };
    let mut host = Host::new(bundled, |call| {
        assert!(!global, "bundled entry selected over a registered global");
        observe(call)
    });
    if global {
        host.register(entry, observe);
    }
    let other = if bin == Bin::Npm { Bin::Npx } else { Bin::Npm };
    host.register(directory.join(cli_path(other)), |_| panic!("wrong CLI"));
    let mut stderr = Vec::new();
    let status = host.dispatch("node".into(), bin, literal_args(), Ok(prefix), &mut stderr);
    assert_eq!(status, 0);
    assert_eq!(calls.get(), 1);
    assert!(stderr.is_empty());
}

#[test]
fn global_npm() {
    check(Bin::Npm, true);
}

#[test]
fn global_npx() {
    check(Bin::Npx, true);
}

#[test]
fn bundled_npm() {
    check(Bin::Npm, false);
}

#[test]
fn bundled_npx() {
    check(Bin::Npx, false);
}

#[test]
fn prefix_error_blocks_dispatch() {
    let mut host = Host::new("bin".into(), |_| panic!("unexpected CLI dispatch"));
    let mut stderr = Vec::new();
    let status = host.dispatch(
        "node".into(),
        Bin::Npm,
        vec!["--version".into()],
        Err("bad config".into()),
        &mut stderr,
    );
    assert_eq!(status, 1);
    assert_eq!(
        stderr,
        b"bad config\nCould not determine Node.js install directory\n"
    );
}

#[test]
fn prefix_configuration_cannot_load_unregistered_code() {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path();
    let prefix = cwd.join("global prefix");
    let directory = prefix.join("node_modules/npm/bin");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("npm-cli.js"), "throw Error('not trusted')").unwrap();
    fs::write(cwd.join("package.json"), "{}").unwrap();
    let vars: [(OsString, OsString); 4] = [
        ("HOME".into(), cwd.as_os_str().to_owned()),
        ("npm_config_prefix".into(), prefix.clone().into_os_string()),
        ("npm_config_userconfig".into(), cwd.join("user").into()),
        ("npm_config_globalconfig".into(), cwd.join("global").into()),
    ];
    let result = configured_prefix(cwd, vars.clone());
    assert_eq!(result.as_deref().unwrap(), prefix);
    let mut host = Host::new("bin".into(), |call| {
        assert_eq!(call.cli, Path::new("bin/npm-cli.js"));
        assert_eq!(call.args, ["--prefix", "other"]);
        17
    });
    let args = vec!["--prefix".into(), "other".into()];
    let mut stderr = Vec::new();
    let status = host.dispatch("node".into(), Bin::Npm, args, result, &mut stderr);
    assert_eq!(status, 17);
    assert!(stderr.is_empty());

    let mut bad = vars;
    fs::write(cwd.join("user"), "").unwrap();
    bad[3].1 = bad[2].1.clone();
    let result = configured_prefix(cwd, bad);
    let status = host.dispatch("node".into(), Bin::Npx, vec![], result, &mut stderr);
    assert_eq!(status, 1);
    let error = String::from_utf8(stderr).unwrap();
    assert!(error.contains("double-loading config"), "{error}");
    assert!(error.ends_with("Could not determine Node.js install directory\n"));
}
