//! npm/cli test/lib/commands/completion.js, also checked against the pinned CLI.
use std::{fs, path::Path, process::Command};
fn complete_at(dir: &Path, words: &[&str], line: &str, point: usize, index: usize) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("COMP_CWORD", index.to_string())
        .env("COMP_LINE", line)
        .env("COMP_POINT", point.to_string())
        .args(["completion", "--"])
        .args(words)
        .output()
        .unwrap();
    assert!(out.status.success(), "{words:?} {out:?}");
    String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n")
}
fn complete(line: &str) -> String {
    let d = tempfile::tempdir().unwrap();
    let words = line.split(' ').collect::<Vec<_>>();
    complete_at(d.path(), &words, line, line.len(), words.len() - 1)
}
#[test]
fn shell_profiles() {
    let d = tempfile::tempdir().unwrap();
    let line = "mod completion ";
    let command = || complete_at(d.path(), &["mod", "completion", ""], line, line.len(), 2);
    assert_eq!(command(), "");
    for file in [".zshrc", ".bashrc"] {
        fs::write(d.path().join(file), "aaa").unwrap();
    }
    assert_eq!(command(), ">>,~/.zshrc\n>>,~/.bashrc\n");
    assert_eq!(
        complete_at(
            d.path(),
            &["mod", "completion", "x", ""],
            "mod completion x ",
            17,
            3
        ),
        ""
    );
}
#[test]
fn dump_script() {
    let d = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .env_remove("COMP_CWORD")
        .env("MSYSTEM", "MINGW64")
        .arg("completion")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
        "_mod_complete() {\n    local line\n    COMPREPLY=()\n    while IFS= read -r line; do\n        COMPREPLY+=(\"$line\")\n    done < <(COMP_CWORD=\"$COMP_CWORD\" COMP_LINE=\"$COMP_LINE\" COMP_POINT=\"$COMP_POINT\" command mod completion -- \"${COMP_WORDS[@]}\")\n}\ncomplete -o default -F _mod_complete mod\n"
    );
}
#[cfg(unix)]
#[test]
fn closed_pipe_while_dumping() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let (reader, writer) = UnixStream::pair().unwrap();
    drop(reader);
    let d = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .env_remove("COMP_CWORD")
        .arg("completion")
        .stdout(OwnedFd::from(writer))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty());
}
#[cfg(windows)]
#[test]
fn windows_without_git_bash() {
    let d = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .env_remove("COMP_CWORD")
        .env("MSYSTEM", "nogmingw")
        .env("TERM", "notcygwin")
        .arg("completion")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("ENOTSUP") && err.contains("completion supported only in MINGW"));
}
#[test]
fn commands_and_aliases() {
    assert_eq!(complete("mod conf"), "config\n");
    assert_eq!(
        complete("mod a"),
        "access\napprove-scripts\naudit\nauthor\nadd\n"
    );
    assert_eq!(complete("mod compute"), "");
    assert_eq!(complete("mod access "), "get\ngrant\nlist\nrevoke\nset\n");
    assert_eq!(complete("mod access p"), "");
    assert_eq!(complete("mod 'whoami' "), "");
    assert_eq!(complete("mod 'access' gr"), "grant\n");
}
#[test]
fn cursor() {
    let d = tempfile::tempdir().unwrap();
    let middle = complete_at(d.path(), &["mod", "ins"], "mod install", 7, 1);
    assert!(middle.lines().any(|s| s == "install"));
    assert_eq!(
        complete_at(d.path(), &["mod", "install"], "mod inst", 8, 1),
        "install\ninstall-ci-test\ninstall-scripts\ninstall-test\ninst\ninsta\ninstal\ninstall-clean\n"
    );
    assert_eq!(
        complete_at(
            d.path(),
            &["mod", "trust", "github"],
            "mod trust github ",
            19,
            3
        ),
        ""
    );
}
#[test]
fn flags_and_terminator() {
    for line in [
        "mod install --v",
        "mod install --no-v",
        "mod -- install --",
        "mod --registry install",
        "mod install --unknown ",
        "mod completion --",
        "mod install -- pkg",
        "mod install pack",
    ] {
        assert_eq!(complete(line), "", "{line}");
    }
}
#[test]
fn trust_flags() {
    assert_eq!(
        complete("mod trust "),
        "github\ngitlab\ncircleci\nlist\nrevoke\n"
    );
    assert_eq!(complete("mod trust g"), "github\ngitlab\n");
    let shared = "--environment\n--env\n--allow-publish\n--allow-stage-publish\n--allow-staged-publish\n--dry-run\n--json\n--registry\n--yes\n--no-allow-publish\n--no-allow-stage-publish\n--no-allow-staged-publish\n--no-dry-run\n--no-json\n--no-yes\n";
    assert_eq!(
        complete("mod trust github --"),
        format!("--file\n--repository\n--repo\n{shared}")
    );
    assert_eq!(
        complete("mod trust gitlab --"),
        format!("--file\n--project\n{shared}")
    );
    assert_eq!(
        complete("mod trust github --re"),
        "--repository\n--repo\n--registry\n"
    );
    assert_eq!(complete("mod trust gitlab --pro"), "--project\n");
    assert_eq!(
        complete("mod trust github --repo"),
        "--repository\n--repo\n"
    );
    for arg in ["--file value", "--yes ", "--file ", "--repo "] {
        assert_eq!(complete(&format!("mod trust github {arg}")), "");
    }
}

#[test]
fn stage_actions() {
    assert_eq!(
        complete("mod stage "),
        "publish\nlist\nview\napprove\nreject\ndownload\n"
    );
    assert_eq!(complete("mod stage publish "), "");
}

#[test]
fn shell_suppresses_unknown_provider_actions() {
    for command in [
        "audit",
        "access",
        "team",
        "org",
        "profile",
        "install-scripts",
    ] {
        let line = format!("mod {command} unknown ");
        assert_eq!(complete(&line), "", "{line}");
    }
}
