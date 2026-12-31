//! npm/cli test/lib/commands/doctor.js, using local prefixes and a loopback registry.
#[path = "support/registry.rs"]
mod registry;
use serde_json::json;
use std::{fs, net::TcpListener, path::Path, process::Command};
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for d in [
        "cache",
        "global/lib/node_modules",
        "global/bin",
        "node_modules/.bin",
    ] {
        fs::create_dir_all(dir.path().join(d)).unwrap();
    }
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    dir
}
fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("NO_PROXY", "*")
        .env("npm_config_prefix", dir.join("global"))
        .env("npm_config_cache", dir.join("cache"))
        .env("npm_config_loglevel", "info")
        .args(["doctor", "--fetch-retries=0"]);
    cmd
}
fn output(cmd: &mut Command, ok: bool) -> (String, String) {
    let o = cmd.output().unwrap();
    assert_eq!(o.status.success(), ok, "{o:?}");
    let stdout = String::from_utf8(o.stdout).unwrap().replace("\n\n", "\n");
    let stderr = String::from_utf8(o.stderr).unwrap();
    (stdout, stderr)
}
fn ping_check(args: &[&str], status: &'static str, ok: bool) -> (String, String) {
    let dir = project();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = registry::serve(listener, vec![(status, json!({}))]);
    let pair = output(
        command(dir.path()).args(["--registry", &url]).args(args),
        ok,
    );
    assert_eq!(server.join().unwrap()[0].0, "GET /-/ping");
    pair
}

#[test]
fn ping() {
    let (out, err) = ping_check(&["ping"], "200 OK", true);
    assert_eq!(out, "Connecting to the registry\nOk\n");
    assert!(
        err.contains("doctor Running checkup\nmod info doctor Pinging registry"),
        "{err}"
    );
}
#[test]
fn configured_registry() {
    let (out, err) = ping_check(&["registry"], "200 OK", false);
    assert_eq!(
        out,
        "Connecting to the registry\nOk\nChecking configured npm registry\nNot ok\nTry `npm config set registry=https://registry.npmjs.org/`\n"
    );
    assert!(err.contains("Some problems found. See above for recommendations."));
}
#[test]
fn silent_status() {
    let (out, err) = ping_check(&["connection", "--silent"], "200 OK", true);
    assert!(out.is_empty() && err.is_empty(), "{out} {err}");
    let (out, err) = ping_check(&["connection", "--silent"], "404 Not Found", false);
    assert!(
        out.is_empty()
            && err.contains(
                "Some problems found. Check logs or disable silent mode for recommendations."
            ),
        "{err}"
    );
}
#[test]
fn color_failure() {
    // npm/cli 7acc3775 test/lib/commands/doctor.js "ping 404 in color"
    // explicitly sets color to always. A Boolean follows stdout.isTTY.
    let (plain, _) = ping_check(&["connection", "--color"], "404 Not Found", false);
    assert!(plain.starts_with("Connecting to the registry\nNot ok\n"));
    assert!(plain.contains("404") && !plain.contains('\x1b'), "{plain}");
    let args = ["connection", "--color=always"];
    let (out, _) = ping_check(&args, "404 Not Found", false);
    assert!(
        out.starts_with("Connecting to the registry\n\x1b[31mNot ok\x1b[39m\n\x1b[36m")
            && out.contains("404"),
        "{out}"
    );
}
#[test]
fn git() {
    let d = project();
    let (out, err) = output(command(d.path()).arg("git"), true);
    assert!(out.is_empty());
    assert_eq!(err, "mod info doctor Running checkup\n");
}
#[test]
fn invalid_environment() {
    let d = project();
    let bin = d.path().join("standalone");
    fs::create_dir(&bin).unwrap();
    let git = bin.join(if cfg!(windows) { "git.exe" } else { "git" });
    fs::write(&git, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (out, err) = output(
        command(d.path()).env("PATH", &bin).arg("environment"),
        false,
    );
    let mut global = d.path().join("global");
    if !cfg!(windows) {
        global.push("bin");
    }
    assert_eq!(
        out,
        format!(
            "Checking for git executable in PATH\nOk\n{}\nChecking for global bin folder in PATH\nNot ok\nError: Add {} to your $PATH\n",
            git.display(),
            global.display()
        )
    );
    for s in [
        "doctor Running checkup",
        "doctor Finding git in your PATH",
        "doctor getBinPath Finding npm global bin in your PATH",
        "Some problems found. See above for recommendations.",
    ] {
        assert!(err.contains(s), "{err}");
    }
}
#[cfg(windows)]
#[test]
fn permissions_windows() {
    let d = project();
    let (out, err) = output(command(d.path()).arg("permissions"), true);
    assert!(out.is_empty());
    assert_eq!(err, "mod info doctor Running checkup\n");
}
#[cfg(unix)]
#[test]
fn permissions() {
    let d = project();
    let (out, err) = output(command(d.path()).arg("permissions"), true);
    assert_eq!(err, "mod info doctor Running checkup\n");
    assert_eq!(
        out,
        "Checking permissions on cached files (this may take awhile)\nOk\nChecking permissions on local node_modules (this may take awhile)\nOk\nChecking permissions on global node_modules (this may take awhile)\nOk\nChecking permissions on local bin folder\nOk\nChecking permissions on global bin folder\nOk\n"
    );
    fs::remove_dir_all(d.path().join("node_modules")).unwrap();
    assert_eq!(
        output(command(d.path()).arg("permissions"), true),
        (out, err)
    );
    fs::remove_dir_all(d.path().join("global")).unwrap();
    let (out, err) = output(command(d.path()).arg("permissions"), false);
    assert_eq!(out.matches("Not ok").count(), 2);
    assert_eq!(err.matches("error getting info for").count(), 2);
}
#[cfg(unix)]
#[test]
fn cache() {
    let d = project();
    let (out, err) = output(command(d.path()).arg("cache"), true);
    assert_eq!(
        out,
        "Checking permissions on cached files (this may take awhile)\nOk\nVerifying cache contents (this may take awhile)\nOk\nverified 0 tarballs\n"
    );
    for s in [
        "doctor Running checkup",
        "doctor verifyCachedFiles Verifying the npm cache",
        "doctor verifyCachedFiles Verification complete. Stats:",
        "\"badContentCount\": 0",
        "\"reclaimedCount\": 0",
        "\"missingContent\": 0",
        "\"verifiedContent\": 0",
    ] {
        assert!(err.contains(s), "{err}");
    }
}
