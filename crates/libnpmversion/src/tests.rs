//! Port of npm/cli workspaces/libnpmversion/test. Git commands are recorded
//! in order, while manifest writes and the local shell hooks run in isolated
//! directories. No Git command, user configuration or repository is needed.
use super::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    io::Write,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mod-version-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn preloaded_package() {
    let tmp = Temp::new();
    let mut pkg = PackageJson::create(&tmp.0);
    pkg.content = json!({"name":"package set in options"});
    let opts = Options {
        preid: "rc".into(),
        silent: false,
        tag_version_prefix: "=".into(),
        commit_hooks: false,
        allow_same_version: true,
        sign_git_commit: true,
        sign_git_tag: true,
        force: true,
        ignore_scripts: true,
        git_tag_version: false,
        script_shell: Some("/bin/bash".into()),
        message: "hello, i have a message for you".into(),
    };
    assert_eq!(
        version_with_package(&mut pkg, "major", &opts).unwrap(),
        "1.0.0"
    );
    assert_eq!(
        read(&pkg.filename),
        json!({"name":"package set in options","version":"1.0.0"})
    );
}

#[test]
fn read_without_normalization() {
    let tmp = Temp::new();
    for (file, value, indent, newline) in [
        (
            "package.json",
            json!({"name":"foo","_someField":"someValue","bin":"../../../../../../etc/passwd"}),
            "  ",
            "\n",
        ),
        (
            "crlf-tabs.json",
            json!({"name":"curly leaflets tabula rasa","version":"9"}),
            "\t",
            "\r\n",
        ),
        (
            "space-tabs.json",
            json!({"name":"spacetabular","version":"9000.0.1"}),
            "  \t \t",
            "\n",
        ),
    ] {
        let path = tmp.0.join(file);
        let text = format!("{}\n", serde_json::to_string_pretty(&value).unwrap())
            .replace("\n  ", &format!("\n{indent}"))
            .replace('\n', newline);
        fs::write(&path, &text).unwrap();
        let loaded = PackageJson::load_file(&path).unwrap();
        assert_eq!(loaded.content, value);
        assert_eq!(loaded.render().unwrap(), text);
    }
}

#[test]
fn write_with_indent_and_newlines() {
    let tmp = Temp::new();
    let path = tmp.0.join("package.json");
    fs::write(&path, "{\r\n   \"a\": 0\r\n}\r\n").unwrap();
    let mut pkg = PackageJson::load_file(&path).unwrap();
    pkg.content = json!({"a":1,"b":[2,3]});
    pkg.save().unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "{\r\n   \"a\": 1,\r\n   \"b\": [\r\n      2,\r\n      3\r\n   ]\r\n}\r\n"
    );
}

#[test]
fn write_defaults() {
    let tmp = Temp::new();
    let mut pkg = PackageJson::create(&tmp.0);
    pkg.content = json!({"a":1,"b":[2,3]});
    pkg.save().unwrap();
    assert_eq!(
        fs::read_to_string(pkg.filename).unwrap(),
        "{\n  \"a\": 1,\n  \"b\": [\n    2,\n    3\n  ]\n}\n"
    );
}

#[test]
fn retrieve_tag() {
    for (tag, want) in [
        ("this is a version tho: Release-1.2.3 candidate", "1.2.3"),
        (
            "this is a prerelease version tho: Release-1.2.3-pre.1 candidate",
            "1.2.3-pre.1",
        ),
    ] {
        let actual = git::retrieve_tag(&|args| {
            assert_eq!(args, ["describe", "--tags", "--abbrev=0", "--match=*.*.*"]);
            Ok(format!("{tag}\n"))
        })
        .unwrap();
        assert_eq!(actual, want);
    }
    assert_eq!(
        git::retrieve_tag(&|_| Ok("this is not a version\n".into())).unwrap_err(),
        "Tag is not a valid version: \"this is not a version\""
    );
}

#[test]
fn commit_and_tag_arguments() {
    for custom in [false, true] {
        // The upstream unit test bypasses the public defaults, so a missing
        // prefix there stringifies as "undefined". Also cover the real prefix.
        for prefix in ["v", "undefined"] {
            let opts = Options {
                message: if custom {
                    "hello, %s, this is a message for you about %s."
                } else {
                    "v%s"
                }
                .into(),
                commit_hooks: !custom,
                sign_git_commit: custom,
                sign_git_tag: custom,
                allow_same_version: custom,
                tag_version_prefix: prefix.into(),
                ..Default::default()
            };
            let log = RefCell::new(Vec::new());
            git::commit(
                &|args| {
                    log.borrow_mut()
                        .push(args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
                    Ok(String::new())
                },
                "1.2.3",
                &opts,
                false,
            )
            .unwrap();
            let commands = log.into_inner();
            let message = "hello, 1.2.3, this is a message for you about 1.2.3.";
            if custom {
                assert_eq!(
                    commands[1],
                    [
                        "commit",
                        "-n",
                        "--allow-empty",
                        "-S",
                        "-m",
                        message,
                        "--",
                        "package.json"
                    ]
                );
                assert_eq!(
                    commands[2],
                    ["tag", "-sfm", message, "--", &format!("{prefix}1.2.3")]
                );
            } else {
                assert_eq!(
                    commands[1],
                    ["commit", "-m", "v1.2.3", "--", "package.json"]
                );
                assert_eq!(
                    commands[2],
                    ["tag", "-m", "v1.2.3", "--", &format!("{prefix}1.2.3")]
                );
            }
        }
    }
}

#[test]
fn enforce_clean() {
    for (status, force, want, warning) in [
        (Ok(""), false, Ok(true), None),
        (
            Ok(" M package.json"),
            false,
            Err("Git working directory not clean."),
            None,
        ),
        (
            Ok(" M package.json"),
            true,
            Ok(true),
            Some("Git working directory not clean, proceeding forcefully."),
        ),
        (
            Err("ENOGIT"),
            false,
            Ok(false),
            Some(
                "This is a Git checkout, but the git command was not found. npm could not create a Git tag for this release!",
            ),
        ),
        (Err("other"), false, Err("other"), None),
    ] {
        let mut warnings = vec![];
        let actual = git::enforce_clean(
            &|args| {
                assert_eq!(args, ["status", "--porcelain", "--untracked-files=no"]);
                status.map(str::to_owned).map_err(str::to_owned)
            },
            force,
            |w| warnings.push(w.to_owned()),
        );
        assert_eq!(actual, want.map_err(str::to_owned));
        assert_eq!(warnings, warning.into_iter().collect::<Vec<_>>());
    }
}

struct Release {
    dir: Temp,
    git: bool,
    lock: bool,
}

impl Release {
    fn new(git: bool, lock: bool, version: Option<&str>) -> Self {
        let dir = Temp::new();
        let script = if cfg!(windows) {
            "echo %npm_lifecycle_event% %npm_old_version% %npm_new_version%>>trace"
        } else {
            "echo \"$npm_lifecycle_event $npm_old_version $npm_new_version\" >>trace"
        };
        let mut pkg = json!({"name":"foo","_id":"old","scripts":{"preversion":script,"version":script,"postversion":script}});
        if let Some(v) = version {
            pkg["version"] = v.into();
        }
        fs::write(dir.0.join("package.json"), pkg.to_string()).unwrap();
        if lock {
            fs::write(dir.0.join("package-lock.json"),json!({"name":"foo","_id":"old","version":"1.2.0","dependencies":{},"packages":{"":{"name":"foo","version":"1.2.0"}}}).to_string()).unwrap();
        }
        Self { dir, git, lock }
    }
    fn bump(&self, request: &str, want: Result<&str, &str>, opts: Options, ignored_lock: bool) {
        let dir = &self.dir.0;
        let trace = dir.join("trace");
        fs::write(&trace, "").unwrap();
        let mut pkg = PackageJson::load(dir).unwrap();
        let initial = pkg.content.clone();
        let old = initial["version"].as_str().unwrap_or("0.0.0");
        let lock = dir.join("package-lock.json");
        let before = fs::read(&lock).ok();
        let log = |message: &str| {
            writeln!(
                fs::OpenOptions::new().append(true).open(&trace).unwrap(),
                "{message}"
            )
            .unwrap()
        };
        let runner = |args: &[&str]| -> Result<String, String> {
            match args[0] {
                "rev-parse" => Ok(self.git.to_string()),
                "describe" if self.git => {
                    log("retrieve-tag");
                    Ok("release-1.2.3".into())
                }
                "describe" => Err("not a git dir".into()),
                "status" | "check-ref-format" => Ok(String::new()),
                "show-ref" => Err("no existing tag".into()),
                "add" if args[2] == "package-lock.json" && ignored_lock => {
                    Err("ignored lock".into())
                }
                "add" | "commit" | "tag" => {
                    assert_eq!(read(&dir.join("package.json"))["version"], want.unwrap());
                    if self.lock {
                        assert_eq!(read(&lock)["version"], want.unwrap());
                    }
                    log(&args.join(" "));
                    Ok(String::new())
                }
                _ => panic!("unrecognized Git command: {args:?}"),
            }
        };
        let env = BTreeMap::new();
        let actual = update(dir, &mut pkg, request, &opts, &env, &runner);
        assert_eq!(
            actual,
            want.map(str::to_owned).map_err(str::to_owned),
            "{request}"
        );
        let trace = fs::read_to_string(trace).unwrap();
        let Ok(new) = want else {
            assert_eq!(read(&pkg.filename), initial);
            assert_eq!(fs::read(lock).ok(), before);
            assert!(trace.is_empty());
            return;
        };
        assert_eq!(pkg.content["version"], new);
        assert_eq!(read(&pkg.filename), pkg.content);
        assert!(pkg.content.get("_id").is_none());
        if self.lock {
            assert_eq!(
                read(&lock),
                json!({"name":"foo","version":new,"dependencies":{},"packages":{"":{"name":"foo","version":new}}})
            );
        } else {
            assert!(!lock.exists());
        }
        let mut expected = vec![];
        if request == "from-git" {
            expected.push("retrieve-tag".to_owned())
        }
        if !opts.ignore_scripts {
            expected.push(format!("preversion {old} {new}"));
            expected.push(format!("version {old} {new}"));
        }
        if self.git && opts.git_tag_version {
            expected.push("add -- package.json".into());
            let lock = if self.lock && !ignored_lock {
                expected.push("add -- package-lock.json".into());
                " package-lock.json"
            } else {
                ""
            };
            let (empty, force) = if opts.allow_same_version {
                (" --allow-empty", "f")
            } else {
                ("", "")
            };
            expected.push(format!("commit{empty} -m v{new} -- package.json{lock}"));
            expected.push(format!("tag -{force}m v{new} -- v{new}"));
        }
        if !opts.ignore_scripts {
            expected.push(format!("postversion {old} {new}"));
        }
        assert_eq!(
            trace.lines().map(str::trim_end).collect::<Vec<_>>(),
            expected,
            "{request}"
        );
    }
}

fn releases(in_repo: bool) {
    let release = Release::new(in_repo, in_repo, Some("1.2.0"));
    let options = || Options {
        git_tag_version: true,
        ..Default::default()
    };
    release.bump("major", Ok("2.0.0"), options(), in_repo);
    release.bump(
        "minor",
        Ok("2.1.0"),
        Options {
            ignore_scripts: true,
            ..options()
        },
        false,
    );
    release.bump("patch", Ok("2.1.1"), options(), false);
    release.bump("pre", Ok("2.1.1-0"), options(), false);
    release.bump(
        "pre",
        Ok("2.1.1-alpha.0"),
        Options {
            preid: "alpha".into(),
            ..options()
        },
        false,
    );
    if in_repo {
        release.bump(
            "minor",
            Ok("2.2.0"),
            Options {
                ignore_scripts: true,
                git_tag_version: false,
                ..options()
            },
            false,
        );
    }
    release.bump("=v3.2.1", Ok("3.2.1"), options(), false);
    release.bump(
        "invalid version",
        Err("Invalid version: invalid version"),
        options(),
        false,
    );
    release.bump("=v3.2.1", Err("Version not changed"), options(), false);
    release.bump(
        "=v3.2.1",
        Ok("3.2.1"),
        Options {
            allow_same_version: true,
            ..options()
        },
        false,
    );
    if in_repo {
        release.bump("from-git", Ok("1.2.3"), options(), false);
        Release::new(true, true, None).bump("2.3.4", Ok("2.3.4"), options(), false);
    } else {
        release.bump("from-git", Err("not a git dir"), options(), false);
    }
}

#[test]
fn git_releases() {
    releases(true);
}

#[test]
fn non_git_releases() {
    releases(false);
}

#[test]
fn missing_or_ignored_lock() {
    for lock in [true, false] {
        Release::new(true, lock, Some("1.2.0")).bump(
            "patch",
            Ok("1.2.1"),
            Options {
                git_tag_version: true,
                ..Default::default()
            },
            true,
        );
    }
}

#[test]
fn npm_defaults() {
    let opts = Options::npm_defaults();
    assert!(!opts.allow_same_version);
    assert!(opts.commit_hooks);
    assert!(!opts.force);
    assert!(opts.git_tag_version);
    assert!(!opts.ignore_scripts);
    assert_eq!(opts.message, "v%s");
    assert!(opts.preid.is_empty());
    assert!(opts.script_shell.is_none());
    assert!(!opts.sign_git_commit);
    assert!(!opts.sign_git_tag);
    assert_eq!(opts.tag_version_prefix, "v");
    assert!(!Options::default().git_tag_version);
    let release = Release::new(true, false, None);
    release.bump("from-git", Ok("1.2.3"), opts, false);
}

#[test]
fn silent_same_version() {
    let release = Release::new(false, false, Some("3.2.1"));
    release.bump(
        "=v3.2.1",
        Ok("3.2.1"),
        Options {
            silent: true,
            allow_same_version: true,
            ..Options::npm_defaults()
        },
        false,
    );
}

#[test]
fn explicit_newlines() {
    let tmp = Temp::new();
    let mut pkg = PackageJson::create(&tmp.0);
    pkg.content = json!({"a":1,"b":[2,3]});
    let path = tmp.0.join("x");
    fs::write(&path, pkg.render_with_format("\t", "XYZ\n").unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "{XYZ\n\t\"a\": 1,XYZ\n\t\"b\": [XYZ\n\t\t2,XYZ\n\t\t3XYZ\n\t]XYZ\n}XYZ\n"
    );
}
