//! npm/pacote v22.0.1 test/git.js:206. Only the test fixture speaks git://.
//! Commands accepting package input continue to require HTTPS or local files.
#![cfg(target_os = "linux")]

use std::{
    fs,
    io::Read,
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Managed(Child);

impl Drop for Managed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn isolated(program: &Path, base: &Path) -> Command {
    let mut child = Command::new(program);
    child
        .current_dir(base)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", base)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "git")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    child
}

#[test]
fn spawn_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let git = |args: &[&str]| {
        let result = isolated(Path::new("git"), base)
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let executable = Path::new(&git(&["--exec-path"])).join("git-daemon");
    git(&["init", "--quiet", "--template=", "-b", "main", "repo"]);
    git(&[
        "-C",
        "repo",
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "fixture",
    ]);
    let expected = git(&["-C", "repo", "rev-parse", "HEAD"]);
    let repo = base.join("repo");
    fs::write(repo.join(".git/git-daemon-export-ok"), "").unwrap();

    let address = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let log = base.join("daemon.log");
    // Invoke git-daemon directly: the supervised PID owns the listener.
    let mut daemon = Managed(
        isolated(&executable, base)
            .arg("--listen=127.0.0.1")
            .arg(format!("--port={}", address.port()))
            .arg(format!("--base-path={}", base.display()))
            .arg("--verbose")
            .arg(&repo)
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = fs::read_to_string(&log).unwrap();
        assert!(daemon.0.try_wait().unwrap().is_none(), "{status}");
        if status.contains("Ready to rumble") {
            break;
        }
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let url = format!("git://{address}/repo");
    assert!(modpkg_git::validate_remote(&url).is_err());
    let mut client = Managed(
        isolated(Path::new("git"), base)
            .args(["ls-remote", "--", &url, "HEAD"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    loop {
        if let Some(status) = client.0.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < deadline, "local Git lookup timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut output = String::new();
    client
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert_eq!(output.trim(), format!("{expected}\tHEAD"));
    drop(client);
    drop(daemon);
    dir.close().unwrap();
}
