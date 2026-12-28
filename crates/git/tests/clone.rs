//! npm/git v8 test/clone.js and test/spawn.js. All repositories are local.
//! Commands use argument vectors on every OS, so neither cmd nor sh interprets
//! spaces. Gitlinks are constructed without executing a submodule checkout.
use modpkg_git::{checkout, revs, valid_sha};
use std::{fs, path::Path, process::Command};
use url::Url;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CONFIG_GLOBAL", dir.join("no-user-config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args([
            "--no-replace-objects",
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
fn init(dir: &Path) {
    let line = git(dir, &["init", "--template=", "-b", "main"]);
    assert!(
        line.starts_with("Initialized empty Git repository in "),
        "{line}"
    );
    assert!(
        line.replace('\\', "/").ends_with(&format!(
            "/{}/.git/",
            dir.file_name().unwrap().to_string_lossy()
        )),
        "{line}"
    );
    assert!(dir.join(".git/HEAD").is_file());
}
#[test]
fn setup_repo() {
    let tmp = tempfile::tempdir().unwrap();
    init(tmp.path());
}

fn commit(dir: &Path, name: &str, contents: &str) {
    fs::write(dir.join(name), contents).unwrap();
    git(dir, &["add", "--", name]);
    git(dir, &["commit", "-m", name]);
}

fn history(root: &Path) -> String {
    commit(root, "foo", "bar");
    git(root, &["tag", "-a", "asdf", "-m", "asdf"]);
    commit(root, "bar", "foo");
    git(root, &["tag", "quux"]);
    commit(root, "bob", "obo");
    commit(root, "pull-file", "a humble request that you pull");
    git(root, &["update-ref", "refs/pull/1/head", "HEAD"]);
    commit(root, "rando-ref", "some rando ref");
    git(root, &["update-ref", "refs/rando/file", "HEAD"]);
    commit(root, "other-file", "file some other bits");
    git(root, &["tag", "-am", "version 1.2.3", "version-1.2.3"]);
    git(root, &["tag", "-am", "too big", "699007199254740992.0.0"]);
    commit(root, "gleep", "glorp");
    git(root, &["tag", "-am", "head version", "69.42.0"]);
    let parent = git(root, &["rev-parse", "HEAD^"]);
    assert!(valid_sha(&parent));
    let refs = revs(Url::from_directory_path(root).unwrap().as_str(), true).unwrap();
    assert_eq!(refs.versions["1.2.3"].sha, parent);
    assert_eq!(refs.versions["69.42.0"].sha, refs.refs["HEAD"].sha);
    assert_eq!(refs.refs["pull/1"].kind, "pull");
    assert_eq!(refs.refs["refs/rando/file"].kind, "other");
    assert_eq!(refs.refs["quux"].kind, "tag");
    assert_eq!(refs.refs["asdf"].kind, "tag");
    parent
}
#[test]
fn create_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(root);
    let sha = history(root);
    let stage = tempfile::tempdir().unwrap();
    let url = Url::from_directory_path(root).unwrap();
    let dir = checkout(url.as_str(), &sha, stage.path(), true).unwrap();
    assert_eq!(git(dir.path(), &["rev-parse", "HEAD"]), sha);
    assert!(!dir.path().join("gleep").exists());
}
#[test]
fn submodule_fixture() {
    let sub = tempfile::tempdir().unwrap();
    init(sub.path());
    commit(sub.path(), "file", "data");
    let sub_sha = git(sub.path(), &["rev-parse", "HEAD"]);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    init(dir);
    commit(dir, "file", "data");
    let url = Url::from_directory_path(sub.path()).unwrap();
    fs::write(
        dir.join(".gitmodules"),
        format!("[submodule \"fooblz\"]\n path = fooblz\n url = {url}\n"),
    )
    .unwrap();
    git(dir, &["add", ".gitmodules"]);
    git(
        dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000",
            &sub_sha,
            "fooblz",
        ],
    );
    git(dir, &["commit", "-m", "add submodule"]);
    let sha = history(dir);
    let stage = tempfile::tempdir().unwrap();
    let remote = Url::from_directory_path(dir).unwrap();
    let err = checkout(remote.as_str(), &sha, stage.path(), true).unwrap_err();
    assert!(err.to_string().starts_with("ENOTSUP"));
    assert_eq!(fs::read_dir(stage.path()).unwrap().count(), 0);
}

#[test]
fn spaces_in_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("regular repo");
    fs::create_dir(&dir).unwrap();
    init(&dir);
    commit(&dir, "hello world", "ok");
    let remote = Url::from_directory_path(dir.join(".git")).unwrap();
    let refs = revs(remote.as_str(), true).unwrap();
    let target = tmp.path().join("clone with spaces");
    fs::create_dir(&target).unwrap();
    let result = checkout(remote.as_str(), &refs.refs["HEAD"].sha, &target, true).unwrap();
    let clone = Url::from_directory_path(result.path()).unwrap();
    let actual = revs(clone.as_str(), true).unwrap();
    assert!(refs.shas.keys().eq(actual.shas.keys()));
    assert_eq!(fs::read(result.path().join("hello world")).unwrap(), b"ok");
}

// The upstream test substitutes a Node helper that writes stderr and exits 1.
// Construct the same process output directly without running a script.
#[test]
fn spawn_errors() {
    use modpkg_git::{GitError, GitFailure};
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    for (stderr, kind, message) in [
        (
            "error: pathspec 'foo' did not match any file(s) known to git",
            GitError::Pathspec,
            "The git reference could not be found",
        ),
        (
            "error: something really bad happened to git",
            GitError::Unknown,
            "An unknown git error occurred",
        ),
    ] {
        let mut command = Command::new("git");
        command.args(["checkout", "foo"]);
        let output = std::process::Output {
            #[cfg(unix)]
            status: std::process::ExitStatus::from_raw(1 << 8),
            #[cfg(windows)]
            status: std::process::ExitStatus::from_raw(1),
            stdout: vec![],
            stderr: stderr.as_bytes().to_vec(),
        };
        let failure = GitFailure::new(&command, output);
        assert_eq!(failure.kind, kind);
        assert_eq!(failure.command, "git");
        assert_eq!(failure.args, ["checkout", "foo"]);
        assert_eq!(failure.output.status.code(), Some(1));
        #[cfg(unix)]
        assert!(failure.output.status.signal().is_none());
        assert!(failure.output.stdout.is_empty());
        assert_eq!(failure.output.stderr, stderr.as_bytes());
        assert_eq!(failure.kind.to_string(), message);
        assert_eq!(failure.to_string(), format!("EGIT: {message}"));
        assert_eq!(format!("{failure:?}"), format!("EGIT: {message}"));
    }
}

#[test]
fn allow_replace_arguments() {
    use modpkg_git::SpawnOptions;
    let allow = SpawnOptions {
        allow_replace: true,
    };
    let default = SpawnOptions::default();
    let plain = ["a", "b", "c"];
    let explicit = ["--no-replace-objects", "a", "b", "c"];
    assert_eq!(allow.arguments(&plain), plain);
    assert_eq!(default.arguments(&plain), explicit);
    assert_eq!(allow.arguments(&explicit), explicit);
    assert_eq!(default.arguments(&explicit), explicit);
}

#[test]
fn local_replacement_history() {
    use modpkg_git::{SpawnOptions, checkout_local_ancestor};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    init(root);
    commit(root, "base", "original");
    commit(root, "second", "original");
    let original = git(root, &["rev-parse", "HEAD"]);
    git(root, &["checkout", "-b", "replacement-branch"]);
    commit(root, "replacement-file", "replacement contents");
    let replacement = git(root, &["rev-parse", "HEAD"]);
    git(root, &["checkout", "main"]);
    commit(root, "post-replacement", "after replacement");
    git(root, &["replace", &original, &replacement]);

    let stage = tempfile::tempdir().unwrap();
    let url = Url::from_directory_path(root).unwrap();
    let parent = stage.path();
    let plain = checkout_local_ancestor(url.as_str(), 2, parent, SpawnOptions::default()).unwrap();
    assert!(!plain.path().join("replacement-file").exists());
    let allow = SpawnOptions {
        allow_replace: true,
    };
    let changed = checkout_local_ancestor(url.as_str(), 2, parent, allow).unwrap();
    assert_eq!(
        fs::read_to_string(changed.path().join("replacement-file")).unwrap(),
        "replacement contents"
    );
    assert_eq!(git(changed.path(), &["rev-parse", "HEAD"]), replacement);
    let pinned = checkout(url.as_str(), &original, parent, true).unwrap();
    assert_eq!(git(pinned.path(), &["rev-parse", "HEAD"]), original);
    assert!(!pinned.path().join("replacement-file").exists());
}

// npm/git test/clone.js:76. Launch git-daemon directly so Drop owns the
// listening process, not a wrapper. Never signal a PID parsed from output.
// The fixture uses git:// only as a local oracle for the file transport.
#[cfg(target_os = "linux")]
#[test]
fn spawn_daemon() {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        process::{Child, Stdio},
        sync::mpsc,
        thread,
        time::Duration,
    };

    struct Daemon(Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let repo = base.join("fixture");
    fs::create_dir(&repo).unwrap();
    init(&repo);
    let parent = history(&repo);
    let exported = repo.join(".git");
    fs::write(exported.join("git-daemon-export-ok"), "").unwrap();
    let exec_path = git(&base, &["--exec-path"]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mut server = Command::new(Path::new(&exec_path).join("git-daemon"));
    server
        .current_dir(&base)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("--listen=127.0.0.1")
        .arg(format!("--port={}", addr.port()))
        .arg(format!("--base-path={}", base.display()))
        .args([
            "--verbose",
            "--strict-paths",
            "--init-timeout=5",
            "--timeout=5",
            "--max-connections=2",
        ])
        .arg(&exported)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    drop(listener);
    let mut daemon = Daemon(server.spawn().unwrap());
    let stderr = daemon.0.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let ready = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(ready.contains("Ready to rumble"), "{ready}");

    let client = Command::new("git")
        .current_dir(&base)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "git")
        .args(["ls-remote", "--"])
        .arg(format!("git://{addr}/fixture/.git"))
        .output()
        .unwrap();
    assert!(client.status.success(), "{client:?}");
    drop(daemon);
    reader.join().unwrap();

    let refs = modpkg_git::lines_to_revs(std::str::from_utf8(&client.stdout).unwrap());
    let remote = Url::from_directory_path(&repo).unwrap();
    assert_eq!(refs, revs(remote.as_str(), true).unwrap());
    assert_eq!(refs.versions["1.2.3"].sha, parent);
    for (reference, file) in [
        ("HEAD", "gleep"),
        ("refs/rando/file", "rando-ref"),
        ("pull/1", "pull-file"),
        ("version-1.2.3", "other-file"),
    ] {
        let sha = &refs.refs[reference].sha;
        assert!(valid_sha(sha));
        let dir = checkout(remote.as_str(), sha, &base, true).unwrap();
        assert_eq!(git(dir.path(), &["rev-parse", "HEAD"]), *sha);
        assert!(dir.path().join(file).is_file());
    }
}

// npm/git test/clone.js:180,202. CI exercises the native Windows and POSIX
// path implementations. null and undefined map to empty and absent refs.
fn local_matrix(repo: &Path, links: &[(&str, &str)]) {
    use modpkg_git::{LocalCloneOptions, clone_local};
    let pin = history(repo);
    let head = git(repo, &["rev-parse", "HEAD"]);
    let pull = git(repo, &["rev-parse", "refs/pull/1/head"]);
    let rando = git(repo, &["rev-parse", "refs/rando/file"]);
    let remote = Url::from_directory_path(repo).unwrap();
    let stage = tempfile::tempdir().unwrap();
    for shallow in [true, false] {
        let options = LocalCloneOptions {
            shallow,
            submodules: links,
        };
        for (reference, expected) in [
            (None, &head),
            (Some(""), &head),
            (Some("refs/rando/file"), &rando),
            (Some("pull/1"), &pull),
            (Some("699007199254740992.0.0^^"), &pull),
            (Some("semver:1.x"), &pin),
            (Some(pin.as_str()), &pin),
        ] {
            let dir = clone_local(remote.as_str(), reference, stage.path(), &options)
                .unwrap_or_else(|e| panic!("ref={reference:?}, shallow={shallow}: {e}"));
            let sha = git(dir.path(), &["rev-parse", "HEAD"]);
            assert!(valid_sha(&sha));
            assert_eq!(&sha, expected);
            assert_eq!(dir.path().join(".git/shallow").exists(), shallow);
            if !links.is_empty() {
                let sub = dir.path().join("fooblz");
                assert!(sub.is_dir());
                assert_eq!(fs::read_to_string(sub.join("gleep")).unwrap(), "glorp");
                assert!(!sub.join("later").exists());
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn local_clone_references() {
    local_clone_references_matrix();
}

#[cfg(windows)]
#[test]
fn local_clone_references_windows() {
    local_clone_references_matrix();
}

fn local_clone_references_matrix() {
    let root = tempfile::tempdir().unwrap();
    init(root.path());
    local_matrix(root.path(), &[]);
}

#[cfg(unix)]
#[test]
fn local_clone_with_authorized_gitlink() {
    local_clone_with_authorized_gitlink_matrix();
}

#[cfg(windows)]
#[test]
fn local_clone_with_authorized_gitlink_windows() {
    local_clone_with_authorized_gitlink_matrix();
}

fn local_clone_with_authorized_gitlink_matrix() {
    use modpkg_git::{LocalCloneOptions, clone_local};
    let sub = tempfile::tempdir().unwrap();
    init(sub.path());
    commit(sub.path(), "gleep", "glorp");
    let pin = git(sub.path(), &["rev-parse", "HEAD"]);
    commit(sub.path(), "later", "must not use HEAD");

    let root = tempfile::tempdir().unwrap();
    let repo = root.path();
    init(repo);
    commit(repo, "file", "data");
    commit(
        repo,
        ".gitmodules",
        "[submodule \"fooblz\"]\n path = fooblz\n url = ../untrusted\n",
    );
    git(
        repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000",
            &pin,
            "fooblz",
        ],
    );
    git(repo, &["commit", "-m", "add submodule"]);
    let remote = Url::from_directory_path(repo).unwrap();
    let stage = tempfile::tempdir().unwrap();
    let forbidden = [("fooblz", "https://example.invalid/repo")];
    for links in [&[][..], &forbidden[..]] {
        let options = LocalCloneOptions {
            shallow: true,
            submodules: links,
        };
        assert!(clone_local(remote.as_str(), None, stage.path(), &options).is_err());
        assert_eq!(fs::read_dir(stage.path()).unwrap().count(), 0);
    }
    let source = Url::from_directory_path(sub.path()).unwrap();
    local_matrix(repo, &[("fooblz", source.as_str())]);
}
