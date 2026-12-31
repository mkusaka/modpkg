//! Local fixtures covering pacote/lib/git.js resolution and pinning.
use modpkg_config::Config;
use modpkg_npm_package_arg::{PackageSpec, resolve as parse};
use modpkg_pacote::git::{manifest, matches_origin, resolve, tarball};
use std::{fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("empty"))
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
fn commit(dir: &Path, package: &str) -> String {
    fs::write(dir.join("package.json"), package).unwrap();
    git(dir, &["add", "--", "package.json"]);
    git(dir, &["commit", "-m", "fixture"]);
    git(dir, &["rev-parse", "HEAD"])
}
fn spec(raw: &str) -> PackageSpec {
    parse(Some("example"), raw, Path::new(".")).unwrap()
}
fn local(dir: &Path) -> String {
    git(dir, &["init", "--quiet", "--template=", "-b", "main"]);
    let url = dir.to_str().unwrap().replace('\\', "/").replace(' ', "%20");
    format!("git+file:///{}", url.trim_start_matches('/'))
}

#[test]
fn pins_branches_tags_and_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let url = local(d);
    let cfg = Config::default();
    let first = commit(
        d,
        r#"{"name":"example","version":"1.0.0","integrity":"untrusted","link":true}"#,
    );
    git(d, &["tag", "-a", "v1.0.0", "-m", "annotated"]);
    let second = commit(d, r#"{"name":"example","version":"2.0.0"}"#);
    git(d, &["tag", "release-v2.0.0"]);
    // npm/pacote v22.0.1 test/git.js "basic stuff": distinguish HEAD
    // from a release range by putting the latest branch on the older tag.
    git(d, &["branch", "latest", &first]);
    for (selector, expected) in [
        ("", &second),
        ("#semver:", &second),
        ("#semver:*", &first),
        ("#main", &second),
        ("#v1.0.0", &first),
        ("#semver:^1.0.0", &first),
        ("#semver:^2", &second),
    ] {
        let request = spec(&format!("{url}{selector}"));
        let resolved = resolve(&cfg, &request).unwrap();
        assert!(resolved.ends_with(&format!("#{expected}")), "{resolved}");
        assert!(matches_origin(&request, &resolved));
    }
    // npm/pacote v22.0.1 lib/git.js #resolvedFromRepo passes name and
    // defaultTag, even when choosing a version from synthesized git tags.
    let opts = std::collections::BTreeMap::from([("tag".into(), "next".into())]);
    let next = Config::load_from(d, &Default::default(), &opts, None).unwrap();
    let wildcard = spec(&format!("{url}#semver:*"));
    let chosen = resolve(&next, &wildcard).unwrap();
    assert!(chosen.ends_with(&format!("#{second}")), "{chosen}");
    let missing = spec(&format!("{url}#semver:^3"));
    assert_eq!(
        resolve(&cfg, &missing).unwrap_err(),
        "No matching version found for example@^3."
    );
    let pinned = spec(&format!("{url}#{first}"));
    let doc = manifest(&cfg, &pinned).unwrap();
    assert_eq!(doc["version"], "1.0.0");
    assert!(doc.get("integrity").is_none() && doc.get("link").is_none());
    assert!(!matches_origin(&pinned, &format!("{url}#{second}")));
    let data = tarball(&cfg, doc["resolved"].as_str().unwrap()).unwrap();
    let out = tempfile::tempdir().unwrap();
    modpkg_pacote::extract(&data, out.path()).unwrap();
    let pkg: serde_json::Value =
        serde_json::from_slice(&fs::read(out.path().join("package.json")).unwrap()).unwrap();
    assert_eq!(pkg["version"], "1.0.0");
    assert!(!out.path().join(".git").exists());
    assert!(tarball(&cfg, &format!("{url}#main")).is_err());
    assert!(tarball(&cfg, &format!("{url}#{}", "a".repeat(40))).is_err());
    assert!(resolve(&cfg, &spec(&format!("{url}#missing"))).is_err());
}
#[test]
fn pins_are_origin_bound() {
    let sha = "a".repeat(40);
    let hosted = spec(&format!("github:example/project#{sha}"));
    let pinned = resolve(&Config::default(), &hosted).unwrap();
    assert_eq!(
        pinned,
        format!("git+https://github.com/example/project.git#{sha}")
    );
    assert!(matches_origin(&hosted, &pinned));
    assert!(!matches_origin(
        &hosted,
        &pinned.replace("github.com", "other.invalid")
    ));
    assert!(!matches_origin(
        &hosted,
        &format!("git+file:///tmp/example#{sha}")
    ));
    for invalid in [
        "-x",
        "ext::bad",
        "ssh://git@example.invalid/repo",
        "http://example.invalid/repo",
        "https://user:pass@example.invalid/repo",
        "file://remote.invalid/repo",
    ] {
        assert!(modpkg_git::validate_remote(invalid).is_err());
    }
    assert!(
        modpkg_git::revs("https://example.invalid/repo", true)
            .unwrap_err()
            .to_string()
            .contains("ENOTCACHED")
    );
}
#[test]
fn reject_unsupported_preparation() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let url = local(d);
    let sha = commit(
        d,
        r#"{"name":"example","version":"1.0.0","scripts":{"prepare":"unsupported fixture script"}}"#,
    );
    let result = tarball(&Config::default(), &format!("{url}#{sha}")).unwrap_err();
    assert!(result.to_string().contains("ENOTSUP"), "{result}");
}
#[test]
#[cfg(unix)]
fn reject_links() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let url = local(d);
    std::os::unix::fs::symlink("package.json", d.join("link")).unwrap();
    git(d, &["add", "link"]);
    let sha = commit(d, r#"{"name":"example","version":"1.0.0"}"#);
    let result = tarball(&Config::default(), &format!("{url}#{sha}")).unwrap_err();
    assert!(result.to_string().contains("ENOTSUP"), "{result}");
}

#[test]
fn github_ssh_lock_requires_exact_origin_and_commit() {
    let sha = "d04e707a1292928d50163ff7545e45c3e84c5ec3";
    let request = spec(&format!("github:uNetworking/uWebSockets.js#{sha}"));
    let lock = format!("git+ssh://git@github.com/uNetworking/uWebSockets.js.git#{sha}");
    assert!(matches_origin(&request, &lock));
    assert_eq!(
        modpkg_hosted_git_info::github_lock_remote(lock.split_once('#').unwrap().0).unwrap(),
        "https://github.com/uNetworking/uWebSockets.js.git"
    );
    for invalid in [
        lock.replace(sha, "HEAD"),
        lock.replace(sha, &"a".repeat(40)),
        lock.replace("github.com", "github.com.invalid"),
        lock.replace("github.com", "github.com:22"),
        lock.replace("git@", "user@"),
        lock.replace("git@", "git:secret@"),
        lock.replace("uNetworking", "unrelated"),
        lock.replace("uNetworking", "other/../uNetworking"),
        lock.replace("uNetworking", "%75Networking"),
        lock.replace(".git#", ".git?ref=x#"),
    ] {
        assert!(!matches_origin(&request, &invalid), "{invalid}");
    }
}

// npm/pacote test/git.js. Use only temporary local repositories instead of
// running git-daemon. Hosted coordinates below are formatting inputs only.
use modpkg_pacote::git::GitFetcher;

// npm/pacote v22.0.1 test/git.js "basic stuff": extraction reports
// the tarball digest while a cloned manifest omits _integrity.
fn extracted(source: &mut GitFetcher<'_>, pin: &str, from: &str) -> serde_json::Value {
    let digest = modpkg_ssri::from_data(source.tarball().unwrap(), "sha512").unwrap();
    serde_json::json!({"resolved":pin,"integrity":digest.to_string(),"from":from})
}

#[test]
fn git_subdir_extraction() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let url = local(d);
    let sub = d.join("packages/subpkg");
    fs::create_dir_all(&sub).unwrap();
    fs::write(
        sub.join("package.json"),
        r#"{"name":"sub-package","version":"1.0.0","description":"package in subdirectory"}"#,
    )
    .unwrap();
    fs::write(sub.join("index.js"), "console.log('subpkg')").unwrap();
    git(d, &["add", "packages"]);
    let sha = commit(d, r#"{"name":"root-package","version":"1.0.0"}"#);
    let cfg = Config::default();
    // The parser follows npm's field selection, while the fetcher
    // rejects a truncated path before looking up a repository or ref.
    let ambiguous = spec(&format!("{url}#HEAD::path:packages/subpkg:extra"));
    assert_eq!(ambiguous.git_subdir.as_deref(), Some("/packages/subpkg"));
    assert!(matches!(
        GitFetcher::new(&cfg, &ambiguous),
        Err(error) if error.starts_with("EINVALIDGIT")
    ));
    let input = spec(&format!("{url}#HEAD::path:packages/subpkg"));
    let mut fetcher = GitFetcher::new(&cfg, &input).unwrap();
    assert_eq!(fetcher.resolved_sha(), None);
    let out = tempfile::tempdir().unwrap();
    fetcher.extract(out.path()).unwrap();
    assert_eq!(fetcher.resolved_sha(), Some(sha.as_str()));
    let pkg = fetcher.manifest().unwrap();
    assert_eq!(pkg["name"], "sub-package");
    assert_eq!(pkg["version"], "1.0.0");
    assert_eq!(pkg["description"], "package in subdirectory");
    assert!(out.path().join("index.js").is_file());
    assert!(out.path().join("package.json").is_file());
    assert!(!out.path().join("packages").exists());
    assert!(!matches_origin(&input, &format!("{url}#{sha}")));
    for path in [
        "../outside",
        "/absolute",
        "packages//subpkg",
        "./packages",
        ".git",
        "node_modules/other",
        "packages\\subpkg",
        "packages:subpkg",
    ] {
        let pin = spec(&format!("{url}#{sha}::path:{path}"));
        let result = GitFetcher::new(&cfg, &pin).and_then(|mut f| f.manifest().map(|_| ()));
        assert!(
            matches!(&result,Err(error) if error.starts_with("EINVALIDGIT")),
            "{path}: {result:?}"
        );
    }
}

#[test]
fn explicit_ignore_scripts_skips_git_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let url = local(d);
    let opts = std::collections::BTreeMap::from([("ignore-scripts".into(), "true".into())]);
    let cfg = Config::load_from(d, &Default::default(), &opts, None).unwrap();
    let script =
        r#"{"name":"example","version":"1.0.0","scripts":{"install":"echo prepared > foo"}}"#;
    fs::create_dir(d.join("a")).unwrap();
    fs::write(
        d.join("a/package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"prepare":"echo prepared > foo"}}"#,
    )
    .unwrap();
    git(d, &["add", "a"]);
    for pkg in [
        script,
        r#"{"name":"example","version":"1.0.0","workspaces":["a"]}"#,
    ] {
        let sha = commit(d, pkg);
        let input = spec(&format!("{url}#{sha}"));
        let mut fetcher = GitFetcher::new(&cfg, &input).unwrap();
        let out = tempfile::tempdir().unwrap();
        fetcher.extract(out.path()).unwrap();
        for file in ["foo", "a/foo"] {
            assert_eq!(
                out.path().join(file).metadata().unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        }
        assert!(out.path().join("a/package.json").is_file());
        assert!(
            manifest(&Config::default(), &input)
                .unwrap_err()
                .starts_with("ENOTSUP")
        );
    }
}

#[test]
fn integrity_is_not_applied_to_git() {
    let temp = tempfile::tempdir().unwrap();
    let url = local(temp.path());
    let sha = commit(
        temp.path(),
        r#"{"name":"repo","version":"1.0.0","_integrity":"untrusted","_from":"stale"}"#,
    );
    let cfg = Config::default();
    let resolved = format!("{url}#{sha}");
    let mut warned = false;
    let mut fetcher = GitFetcher::new(&cfg, &spec(&resolved))
        .unwrap()
        .with_integrity(Some("sha512-beeffeed"), |level, message| {
            warned = true;
            assert_eq!(level, "warn");
            assert!(message.starts_with("skipping integrity check for"));
        });
    assert!(warned);
    let package = fetcher.manifest().unwrap();
    assert_eq!(package["_id"], "repo@1.0.0");
    assert!(package.get("_integrity").is_none());
    assert_eq!(package["_resolved"], resolved);
    assert_eq!(package["_from"], resolved);

    // npm/pacote v22.0.1 lib/file.js packument reads the fetcher's
    // current integrity, not the cloned manifest's _integrity field.
    let before = fetcher.packument("latest").unwrap();
    let dist = &before["versions"]["1.0.0"]["dist"];
    assert_eq!(dist.get("integrity"), Some(&serde_json::Value::Null));
    let digest = modpkg_ssri::from_data(fetcher.tarball().unwrap(), "sha512").unwrap();
    let after = fetcher.packument("latest").unwrap();
    let version = &after["versions"]["1.0.0"];
    assert_eq!(version["dist"]["integrity"], digest.to_string());
    assert!(version.get("_integrity").is_none());
}

#[test]
fn pinned_sha_formats() {
    let cfg = Config::default();
    for sha in [
        "0d7bd85a85fa2571fa532d2fc842ed099b236ad2",
        "8e3a9b3579ab330238c06b761e7f1b5dc5b4ac6e5a96da4dd2fb3b7411009df8",
    ] {
        let input = spec(&format!("git+https://example.invalid/repo#{sha}"));
        let fetcher = GitFetcher::new(&cfg, &input).unwrap();
        assert_eq!(fetcher.resolved_sha(), Some(sha));
    }
}

#[test]
fn missing_branch_pathspec_error() {
    let temp = tempfile::tempdir().unwrap();
    let url = local(temp.path());
    commit(temp.path(), r#"{"name":"repo","version":"1.0.0"}"#);
    let cfg = Config::default();
    let input = spec(&format!("{url}#this-branch-does-not-exist"));
    let mut fetcher = GitFetcher::new(&cfg, &input).unwrap();
    assert!(fetcher.resolve().unwrap_err().starts_with("EGITPATHSPEC"));
    assert!(fetcher.manifest().unwrap_err().starts_with("EGITPATHSPEC"));
}

#[test]
fn repo_url_rendering() {
    let ssh = "git+ssh://git@github.com/isaacs/abbrev-js";
    let https = "git+https://github.com/isaacs/abbrev-js";
    let auth = "git+https://user:pass@github.com/isaacs/abbrev-js";
    for (raw, want) in [
        ("github:isaacs/abbrev-js", ssh),
        (auth, auth),
        (https, https),
        (ssh, ssh),
        ("git://github.com/isaacs/abbrev-js", ssh),
    ] {
        let host = modpkg_hosted_git_info::from_url(raw).unwrap();
        assert_eq!(modpkg_pacote::git::repo_url(&host), format!("{want}.git"));
    }
}

// npm/pacote v22.0.1 test/git.js "repoUrl function", extended
// to a provider whose HTTPS template has no git+ prefix or .git suffix.
#[test]
fn repo_url_prefixes_plain_https_templates_once() {
    let raw = "https://git.sr.ht/~example/demo#branch";
    let host = modpkg_hosted_git_info::from_url(raw).unwrap();
    assert_eq!(modpkg_pacote::git::repo_url(&host), format!("git+{raw}"));
}

#[test]
fn replace_committish() {
    let scp = "git+ssh://git@some-host:user/repo";
    let ssh = "git+ssh://git@some-host/user/repo";
    let short = "github:user/repo";
    for (raw, want) in [
        (scp, scp),
        (ssh, ssh),
        (short, short),
        (
            "git+https://git@github.com/user/repo",
            "https://git@github.com/user/repo.git",
        ),
        (
            "git+https://github.com/user/repo",
            "https://github.com/user/repo.git",
        ),
        ("git+ssh://git@github.com/user/repo", short),
        ("git+ssh://git@github.com:user/repo", short),
    ] {
        for suffix in ["", "#othersha", "#othersha#otherothersha"] {
            assert_eq!(
                modpkg_pacote::git::add_git_sha(&format!("{raw}{suffix}"), "sha"),
                format!("{want}#sha")
            );
        }
    }
}

#[test]
fn strip_long_committish_at_first_fragment() {
    use std::time::{Duration, Instant};

    let base = "git+ssh://git@some-host/user/repo";
    let raw = format!("{base}{}\nx", "#".repeat(100_000));
    let start = Instant::now();
    let result = modpkg_pacote::git::add_git_sha(&raw, "sha");
    let elapsed = start.elapsed();
    assert_eq!(result, format!("{base}#sha"));
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
}

#[test]
fn pinned_ssh_display_is_separate_from_transport() {
    let cfg = Config::default();
    let sha = "0".repeat(40);
    let hosted = spec(&format!("github:x/y#{sha}"));
    let mut source = GitFetcher::new(&cfg, &hosted).unwrap();
    let github = format!("git+ssh://git@github.com/x/y.git#{sha}");
    assert_eq!(source.resolve().unwrap(), github);
    assert!(matches_origin(&hosted, &github));
    // The installer keeps its canonical HTTPS URL and never runs SSH.
    assert_eq!(
        resolve(&cfg, &hosted).unwrap(),
        format!("git+https://github.com/x/y.git#{sha}")
    );
    let url = format!("git+ssh://git@test/x/y.git#{sha}");
    let private = spec(&url);
    let mut source = GitFetcher::new(&cfg, &private).unwrap();
    assert_eq!(source.resolve().unwrap(), url);
    assert!(!matches_origin(&private, &url));
    assert!(source.tarball().unwrap_err().contains("EINVALIDGIT"));
    for disallowed in [
        url.replace("git@", "git:password@"),
        url.replace("test/", "test:22/"),
        url.replace(&sha, "main"),
    ] {
        let request = spec(&disallowed);
        assert!(GitFetcher::new(&cfg, &request).is_err());
    }
}

// Pinned pacote/test/git.js creates these repositories in setup. The
// prepack-named fixture actually uses a prepare script in its manifest.
#[test]
fn git_preparation_fixtures_require_a_preparer() {
    use serde_json::json;
    for (name, hook) in [
        ("workspaces-root", None),
        ("prepack-root", Some("prepare")),
        ("install-script-root", Some("install")),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        let url = local(repo);
        let script = "echo prepared > foo";
        let sha = if let Some(hook) = hook {
            commit(
                repo,
                &json!({"name":name,"version":"1.0.0","scripts":{(hook):script}}).to_string(),
            )
        } else {
            commit(
                repo,
                &json!({"name":name,"version":"1.2.3","workspaces":["a"]}).to_string(),
            );
            fs::create_dir(repo.join("a")).unwrap();
            fs::write(
                repo.join("a/package.json"),
                json!({"name":"a","version":"1.0.0","scripts":{"prepare":script}}).to_string(),
            )
            .unwrap();
            git(repo, &["add", "a/package.json"]);
            git(repo, &["commit", "-m", "a/package.json"]);
            git(repo, &["rev-parse", "HEAD"])
        };
        let request = spec(&format!("{url}#{sha}"));
        let config = Config::default();
        let mut fetcher = GitFetcher::new(&config, &request).unwrap();
        let output = tempfile::tempdir().unwrap();
        let error = fetcher.extract(output.path()).unwrap_err();
        assert!(
            error.starts_with("ENOTSUP") && error.contains("preparation"),
            "{error}"
        );
        assert!(fs::read_dir(output.path()).unwrap().next().is_none());
        let opts = std::collections::BTreeMap::from([("ignore-scripts".into(), "true".into())]);
        let ignore = Config::load_from(repo, &Default::default(), &opts, None).unwrap();
        let mut archive = GitFetcher::new(&ignore, &request).unwrap();
        assert_eq!(archive.manifest().unwrap()["name"], name);
        archive.extract(output.path()).unwrap();
        let checked = if hook.is_some() {
            output.path().to_owned()
        } else {
            output.path().join("a")
        };
        assert!(checked.join("package.json").is_file());
        assert!(!checked.join("foo").exists());

        #[cfg(unix)]
        if hook != Some("install") {
            use modpkg_npm_packlist::packlist_with_global;
            use modpkg_run_script::{RunOptions, run_script_pkg};
            use serde_json::Value;
            use std::{cell::Cell, io};

            let calls = Cell::new(0);
            let run = |root: &Path, pkg: &Value| -> io::Result<()> {
                calls.set(calls.get() + 1);
                assert_ne!(root, repo);
                assert_eq!(pkg["name"], name);
                let cwd = if hook.is_none() {
                    assert_eq!(pkg["workspaces"], json!(["a"]));
                    root.join("a")
                } else {
                    root.to_owned()
                };
                assert!(!cwd.join("foo").exists());
                let manifest = fs::read(cwd.join("package.json"))?;
                let member: Value = serde_json::from_slice(&manifest)?;
                assert_eq!(member["scripts"]["prepare"], script);
                let mut opts = RunOptions::new(&cwd, "prepare");
                opts.cmd = Some(script.into());
                opts.script_shell = Some("/bin/sh".into());
                let result = run_script_pkg(&opts, &member)?;
                assert_eq!(result.code, 0);
                Ok(())
            };
            let target = tempfile::tempdir().unwrap();
            let mut approved = GitFetcher::new(&config, &request)
                .unwrap()
                .with_preparer(&run, &packlist_with_global);
            assert_eq!(approved.manifest().unwrap()["name"], name);
            approved.extract(target.path()).unwrap();
            let marker = if hook.is_none() { "a/foo" } else { "foo" };
            let generated = fs::read_to_string(target.path().join(marker)).unwrap();
            assert_eq!(generated, "prepared\n");
            assert!(!repo.join(marker).exists());
            let mut ignored = GitFetcher::new(&ignore, &request)
                .unwrap()
                .with_preparer(&run, &packlist_with_global);
            ignored.tarball().unwrap();
            assert_eq!(calls.get(), 1);
        }
    }
}

#[test]
fn git_sha_shaped_branch_is_not_a_pin() {
    let temp = tempfile::tempdir().unwrap();
    let url = local(temp.path());
    let actual = commit(temp.path(), r#"{"name":"repo","version":"0.0.0"}"#);
    let sha = "b".repeat(40);
    git(temp.path(), &["checkout", "-b", &sha]);
    assert_ne!(sha, actual);
    let cfg = Config::default();
    let mut source = GitFetcher::new(&cfg, &spec(&format!("{url}#{sha}"))).unwrap();
    let error = source.manifest().unwrap_err();
    assert!(error.contains("EGITCHECKOUT"), "{error}");
    assert_eq!(source.resolved_sha(), Some(sha.as_str()));
    let mismatch = source.checkout_mismatch().unwrap();
    assert_eq!(mismatch.sha, sha);
    assert_eq!(mismatch.head, actual);
    assert_eq!(
        mismatch.message,
        format!("Commit mismatch: expected SHA {sha} and cloned HEAD {actual}")
    );
    assert!(source.tarball().unwrap_err().contains("EGITCHECKOUT"));
}

#[test]
fn git_preparation_sees_original_ignore_files() {
    use modpkg_npm_packlist::packlist_with_global;

    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let url = local(root);
    fs::write(root.join(".gitignore"), "keep.js\n").unwrap();
    fs::write(root.join(".npmignore"), "drop.js\n").unwrap();
    fs::write(root.join("keep.js"), "keep").unwrap();
    fs::write(root.join("drop.js"), "drop").unwrap();
    git(root, &["add", "-f", "."]);
    let sha = commit(
        root,
        r#"{"name":"fixture","version":"1.0.0","scripts":{"prepare":"unused"}}"#,
    );
    let request = spec(&format!("{url}#{sha}"));
    let config = Config::default();
    let out = tempfile::tempdir().unwrap();
    let run = |dir: &Path, _: &serde_json::Value| {
        assert!(dir.join(".gitignore").is_file());
        assert!(dir.join(".npmignore").is_file());
        fs::write(dir.join("generated"), "prepared")
    };
    GitFetcher::new(&config, &request)
        .unwrap()
        .with_preparer(&run, &packlist_with_global)
        .extract(out.path())
        .unwrap();
    assert!(out.path().join("generated").is_file());
    assert!(out.path().join("keep.js").is_file());
    for excluded in ["drop.js", ".gitignore", ".npmignore"] {
        assert!(!out.path().join(excluded).exists());
    }
}

#[test]
fn regular_first_parent_reference() {
    let dir = tempfile::tempdir().unwrap();
    let url = local(dir.path());
    let mut commits = Vec::new();
    for version in ["1.0.0", "1.1.0", "1.2.0", "2.0.0"] {
        let pkg = serde_json::json!({"name":"repo","version":version});
        commits.push(commit(dir.path(), &pkg.to_string()));
    }
    let expected = git(dir.path(), &["rev-parse", "HEAD~3"]);
    assert_eq!(expected, commits[0]);
    let cfg = Config::default();
    let request = spec(&format!("{url}#HEAD~3"));
    let mut source = GitFetcher::new(&cfg, &request).unwrap();
    assert!(source.resolved_sha().is_none());
    let out = tempfile::tempdir().unwrap();
    let result = source.extract(out.path()).unwrap();
    assert_eq!(result["resolved"], format!("{url}#{expected}"));
    assert_ne!(source.resolved_sha(), Some(commits[3].as_str()));
    assert_eq!(source.manifest().unwrap()["version"], "1.0.0");
    let bytes = fs::read(out.path().join("package.json")).unwrap();
    let pkg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pkg["version"], "1.0.0");

    // npm/pacote v22.0.1 test/git.js "fetch a weird ref" uses HEAD~3.
    // The one-parent aliases resolve without passing expressions to Git.
    for (selector, index) in [("HEAD~", 2), ("HEAD^", 2), ("HEAD^1", 2), ("HEAD^0", 3)] {
        let request = spec(&format!("{url}#{selector}"));
        let pinned = resolve(&cfg, &request).unwrap();
        assert_eq!(pinned, format!("{url}#{}", commits[index]), "{selector}");
    }
    for selector in ["HEAD~4", "HEAD~129", "HEAD~65536", "HEAD~1~1", "HEAD^2"] {
        let bad = spec(&format!("{url}#{selector}"));
        let error = resolve(&cfg, &bad).unwrap_err();
        assert!(error.starts_with("EGITPATHSPEC"), "{selector}: {error}");
    }
}

// Local equivalent of the preparation and packing parts of test/git.js:387
// and :607. No hosted tarball, submodule, install or script is executed.
#[test]
fn symbolic_and_pinned_sources_prepare_the_same_checkout() {
    use modpkg_npm_packlist::packlist_with_global;
    use serde_json::json;
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let url = local(root);
    let tag = commit(root, r#"{"name":"repo","version":"1.0.0"}"#);
    git(root, &["tag", "v1.0.0"]);
    fs::write(root.join(".gitignore"), "unused.txt\n").unwrap();
    fs::write(root.join("prepare.js"), "// fixture").unwrap();
    git(root, &["add", "--", ".gitignore", "prepare.js"]);
    let pkg = json!({
        "name":"repo","version":"1.0.0","description":"just some random thing",
        "scripts":{"prepare":"node prepare.js","test":"node index.js"},
        "files":["index.js","prepare_ran_successfully"]
    });
    let sha = commit(root, &pkg.to_string());
    let pin = format!("{url}#{sha}");
    let cfg = Config::default();
    let prepare = |dir: &Path, _: &serde_json::Value| {
        assert_eq!(fs::read_to_string(dir.join(".gitignore"))?, "unused.txt\n");
        fs::write(dir.join("index.js"), "// generated")?;
        fs::write(dir.join("prepare_ran_successfully"), "")
    };
    let fetch = |raw: &str| {
        GitFetcher::new(&cfg, &spec(raw))
            .unwrap()
            .with_preparer(&prepare, &packlist_with_global)
    };
    let mut head = fetch(&url);
    let mut fixed = fetch(&pin);
    assert_eq!(GitFetcher::TYPES, ["git"]);
    assert!(head.resolved_sha().is_none());
    assert_eq!(fixed.resolved_sha(), Some(sha.as_str()));
    assert_eq!(head.resolve().unwrap(), pin);
    let mut range = fetch(&format!("{url}#semver:1.x"));
    assert!(range.resolved_sha().is_none());
    assert_eq!(range.resolve().unwrap(), format!("{url}#{tag}"));
    // npm/pacote v22.0.1 lib/git.js manifest retains the requested
    // selector in _from after resolving a pin in _resolved.
    for (source, from) in [(&mut head, &url), (&mut fixed, &pin)] {
        let out = tempfile::tempdir().unwrap();
        let result = source.extract(out.path()).unwrap();
        let pack = source.packument("latest").unwrap();
        let dist = &pack["versions"]["1.0.0"]["dist"];
        assert_eq!(dist["integrity"], result["integrity"]);
        assert_eq!(result, extracted(source, &pin, from));
        let mut files = fs::read_dir(out.path())
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        files.sort();
        assert_eq!(
            files,
            ["index.js", "package.json", "prepare_ran_successfully"]
        );
        let manifest = source.manifest().unwrap();
        for (key, expected) in pkg.as_object().unwrap() {
            assert_eq!(&manifest[key], expected);
        }
        assert_eq!(manifest["_id"], "repo@1.0.0");
        assert_eq!(manifest["_resolved"], pin);
        assert_eq!(manifest["_from"], from.as_str());
        assert!(manifest.get("_integrity").is_none());
        let first = std::ptr::from_ref(manifest);
        assert_eq!(first, std::ptr::from_ref(source.manifest().unwrap()));
    }
}

// npm/pacote test/git.js:102,233,387. The only executable fixture code is
// generated here. No package manager, registry, or git daemon is required.
#[cfg(unix)]
mod local_packages {
    use super::*;
    use modpkg_npm_packlist::packlist_with_global;
    use modpkg_pacote::dir::{DirFetcher, Options};
    use modpkg_run_script::{RunOptions, run_script_pkg};
    use serde_json::{Value, json};
    use std::io;

    fn add(root: &Path, name: &str, data: &str) {
        fs::write(root.join(name), data).unwrap();
        git(root, &["add", "--", name]);
        git(root, &["commit", "-m", name]);
    }

    fn dependency(base: &Path) -> String {
        let dir = base.join("abbrev");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"name":"abbrev","version":"1.1.1"}"#,
        )
        .unwrap();
        fs::write(dir.join("index.js"), "module.exports = {}").unwrap();
        let options = Options {
            packlist: Some(&packlist_with_global),
            ignore_scripts: true,
            ..Default::default()
        };
        let archive = DirFetcher::open(&dir, "file:abbrev", options)
            .unwrap()
            .tarball()
            .unwrap();
        let file = base.join("abbrev.tgz");
        fs::write(&file, archive).unwrap();
        format!("file:{}", file.display())
    }

    fn create_repo(base: &Path) -> (String, String, Value) {
        let repo = base.join("repo");
        fs::create_dir(&repo).unwrap();
        let remote = local(&repo);
        let mut package = json!({
            "name":"repo","version":"0.0.0","description":"just some random thing",
            "devDependencies":{"abbrev":dependency(base)},
            "scripts":{"prepare":"node prepare.js","test":"node index.js"},
            "files":["index.js"]
        });
        commit(&repo, &package.to_string());
        add(&repo, ".gitignore", "index.js");
        add(
            &repo,
            "prepare.js",
            r#"require('abbrev');require('fs').writeFileSync('index.js','console.log("ok")')"#,
        );
        add(&repo, "README.md", "some docs");
        package["version"] = "1.0.0".into();
        commit(&repo, &package.to_string());
        git(&repo, &["tag", "-a", "v1.0.0", "-m", "1.0.0"]);
        add(&repo, "README.md", "some docs and some more docs");
        for (reference, output) in [
            ("v1.0.0", "../repo-1.0.0.tgz"),
            ("HEAD", "../repo-HEAD.tgz"),
        ] {
            git(
                &repo,
                &[
                    "archive",
                    "--format=tar.gz",
                    "--prefix=repo/",
                    "-o",
                    output,
                    reference,
                ],
            );
        }
        let head = git(&repo, &["rev-parse", "--revs-only", "HEAD"]);
        (remote, head, package)
    }

    fn create_submodule(base: &Path, pin: &str) -> String {
        let root = base.join("submodule-repo");
        fs::create_dir(&root).unwrap();
        let remote = local(&root);
        commit(&root, r#"{"name":"submod-repo","version":"1.2.3"}"#);
        add(&root, "file", "data");
        add(
            &root,
            ".gitmodules",
            "[submodule \"fooblz\"]\n path = fooblz\n url = ../repo\n",
        );
        git(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000",
                pin,
                "fooblz",
            ],
        );
        git(&root, &["commit", "-m", "add submodule"]);
        add(&root, "foo", "bar");
        git(&root, &["tag", "-a", "asdf", "-m", "asdf"]);
        add(&root, "bar", "foo");
        git(&root, &["tag", "quux"]);
        add(&root, "bob", "obo");
        add(&root, "pull-file", "a humble request that you pull");
        git(&root, &["update-ref", "refs/pull/1/head", "HEAD"]);
        add(&root, "rando-ref", "some rando ref");
        git(&root, &["update-ref", "refs/rando/file", "HEAD"]);
        add(&root, "other-file", "file some other bits");
        git(&root, &["tag", "-am", "version 1.2.3", "version-1.2.3"]);
        git(&root, &["tag", "-am", "too big", "699007199254740992.0.0"]);
        add(&root, "gleep", "glorp");
        git(&root, &["tag", "-am", "head version", "69.42.0"]);
        commit(&root, r#"{"name":"submod-repo","version":"69.42.0"}"#);
        remote
    }

    #[test]
    fn local_repository_snapshots() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let (remote, head, _) = create_repo(base);
        assert!(modpkg_git::valid_sha(&head));
        for (filename, docs) in [
            ("repo-1.0.0.tgz", "some docs"),
            ("repo-HEAD.tgz", "some docs and some more docs"),
        ] {
            let out = tempfile::tempdir().unwrap();
            let bytes = fs::read(base.join(filename)).unwrap();
            modpkg_pacote::extract(&bytes, out.path()).unwrap();
            assert_eq!(
                fs::read_to_string(out.path().join("README.md")).unwrap(),
                docs
            );
            assert!(out.path().join("prepare.js").is_file());
        }
        let pin = resolve(&Config::default(), &spec(&remote)).unwrap();
        assert_eq!(pin, format!("{remote}#{head}"));
    }

    fn check_submodule(base: &Path, remote: &str, head: &str) {
        let url = create_submodule(base, head);
        let request = spec(&url);
        let cfg = Config::default();
        let mut plain = GitFetcher::new(&cfg, &request).unwrap();
        assert!(plain.manifest().unwrap_err().starts_with("ENOTSUP"));
        let links = [("fooblz", remote.strip_prefix("git+").unwrap())];
        let mut subs = GitFetcher::new(&cfg, &request)
            .unwrap()
            .with_local_submodules(&links, &packlist_with_global)
            .unwrap();
        let out = tempfile::tempdir().unwrap();
        subs.extract(out.path()).unwrap();
        assert_eq!(subs.manifest().unwrap()["version"], "69.42.0");
        assert!(!out.path().join(".git").exists());
        let sub = out.path().join("fooblz");
        assert!(!sub.join(".git").exists());
        assert!(!sub.join("index.js").exists());
        let pkg: Value =
            serde_json::from_slice(&fs::read(sub.join("package.json")).unwrap()).unwrap();
        assert_eq!(pkg["name"], "repo");
        assert_eq!(pkg["version"], "1.0.0");
    }

    #[test]
    fn local_repository_gitlink() {
        let tmp = tempfile::tempdir().unwrap();
        let (remote, head, _) = create_repo(tmp.path());
        check_submodule(tmp.path(), &remote, &head);
    }

    #[test]
    fn prepare_and_extract_local_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let (url, head, package) = create_repo(base);
        let cfg = Config::default();
        let prepare = |dir: &Path, pkg: &Value| -> io::Result<()> {
            assert_eq!(pkg, &package);
            let dest = dir.join("node_modules/abbrev");
            fs::create_dir_all(&dest)?;
            modpkg_pacote::file::extract(&fs::read(base.join("abbrev.tgz"))?, &dest)?;
            let mut opts = RunOptions::new(dir, "prepare");
            opts.cmd = Some("node prepare.js".into());
            opts.script_shell = Some("/bin/sh".into());
            assert_eq!(run_script_pkg(&opts, pkg)?.code, 0);
            Ok(())
        };
        let fetch = |raw: &str| {
            GitFetcher::new(&cfg, &spec(raw))
                .unwrap()
                .with_preparer(&prepare, &packlist_with_global)
        };
        let pin = format!("{url}#{head}");
        let mut symbolic = fetch(&url);
        let mut exact = fetch(&pin);
        assert_eq!(GitFetcher::TYPES, ["git"]);
        assert!(symbolic.resolved_sha().is_none());
        assert_eq!(exact.resolved_sha(), Some(head.as_str()));
        assert_eq!(symbolic.resolve().unwrap(), exact.resolve().unwrap());
        let mut range = fetch(&format!("{url}#semver:1.x"));
        assert!(range.resolved_sha().is_none());
        assert_ne!(range.resolve().unwrap(), pin);
        for (source, from) in [(&mut symbolic, &url), (&mut exact, &pin)] {
            let out = tempfile::tempdir().unwrap();
            let result = source.extract(out.path()).unwrap();
            assert_eq!(result, extracted(source, &pin, from));
            let script = fs::read_to_string(out.path().join("index.js")).unwrap();
            assert_eq!(script, r#"console.log("ok")"#);
            assert!(!out.path().join("prepare.js").exists());
            assert!(!out.path().join("node_modules").exists());
            let manifest = source.manifest().unwrap();
            for (k, value) in package.as_object().unwrap() {
                assert_eq!(&manifest[k], value);
            }
            assert_eq!(manifest["_id"], "repo@1.0.0");
            assert_eq!(manifest["_resolved"], pin);
            assert!(manifest.get("_integrity").is_none());
            let cached = std::ptr::from_ref(manifest);
            assert_eq!(cached, std::ptr::from_ref(source.manifest().unwrap()));
        }
        check_submodule(base, &url, &head);
    }

    fn origins() -> modpkg_hosted_git_info::HostRegistry {
        use modpkg_hosted_git_info::{Host, HostRegistry};
        let mut registry = HostRegistry::default();
        for provider in ["localhost", "localhostssh", "localhosthttps"] {
            registry.add_host(Host {
                provider,
                domain: provider,
                protocols: &["git+https", "git+ssh"],
                extract: |_| None,
            });
        }
        registry
    }

    // npm/pacote test/git.js:571,572. Both mock providers use the same
    // local Git origin, corresponding to the shared daemon in the JS suite.
    #[test]
    fn hosted_archive_metadata_and_extraction() {
        use modpkg_pacote::git::HostedArchive;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let (url, head, package) = create_repo(base);
        let resolved = format!("{url}#{head}");
        let data = fs::read(base.join("repo-HEAD.tgz")).unwrap();
        let integrity = modpkg_ssri::from_data(&data, "sha512").unwrap().to_string();
        let cfg = Config::default();
        let registry = origins();
        let prepare = |dir: &Path, pkg: &Value| -> io::Result<()> {
            assert_eq!(pkg, &package);
            let dest = dir.join("node_modules/abbrev");
            fs::create_dir_all(&dest)?;
            modpkg_pacote::file::extract(&fs::read(base.join("abbrev.tgz"))?, &dest)?;
            let mut opts = RunOptions::new(dir, "prepare");
            opts.cmd = Some("node prepare.js".into());
            opts.script_shell = Some("/bin/sh".into());
            assert_eq!(run_script_pkg(&opts, pkg)?.code, 0);
            Ok(())
        };
        // Only the authorized provider snapshot may be used from here.
        fs::remove_dir_all(base.join("repo")).unwrap();
        for provider in ["localhost", "localhostssh"] {
            for prefix in ["repo@", ""] {
                let raw = format!("{prefix}{provider}:repo/x#{head}");
                let mut source = GitFetcher::from_hosted_archive(
                    &cfg,
                    &registry,
                    &raw,
                    |host| {
                        assert_eq!(host.provider, provider);
                        assert_eq!(host.project, "x");
                        assert_eq!(host.user.as_deref(), Some("repo"));
                        url.strip_prefix("git+").map(str::to_owned)
                    },
                    HostedArchive {
                        resolved: &resolved,
                        data: &data,
                        integrity: &integrity,
                    },
                    &packlist_with_global,
                )
                .unwrap()
                .with_preparer(&prepare, &packlist_with_global);
                let manifest = source.manifest().unwrap().clone();
                let pack = source.packument("latest").unwrap();
                assert_eq!(pack["name"], "repo");
                assert_eq!(pack["dist-tags"]["latest"], "1.0.0");
                let version = &pack["versions"]["1.0.0"];
                assert!(version["dist"].is_object());
                let pin = modpkg_ssri::from_data(source.tarball().unwrap(), "sha512")
                    .unwrap()
                    .to_string();
                for doc in [&manifest, version] {
                    for (key, value) in package.as_object().unwrap() {
                        assert_eq!(&doc[key], value);
                    }
                    assert_eq!(doc["_id"], "repo@1.0.0");
                    assert_eq!(doc["_resolved"], resolved);
                    assert_eq!(doc["_integrity"], pin);
                }
                let out = tempfile::tempdir().unwrap();
                source.extract(out.path()).unwrap();
                assert!(!out.path().join("prepare.js").exists());
                assert_eq!(
                    fs::read_to_string(out.path().join("index.js")).unwrap(),
                    r#"console.log("ok")"#
                );
            }
        }
    }

    #[test]
    fn hosted_duplicate_modes_match_remote_fetcher_before_packing() {
        use flate2::{Compression, write::GzEncoder};
        use modpkg_pacote::git::HostedArchive;
        use std::os::unix::fs::PermissionsExt;

        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        let url = local(root);
        let manifest = r#"{"name":"repo","version":"1.0.0"}"#;
        let head = commit(root, manifest);
        let mut writer = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (name, mode, body) in [
            ("package.json", 0o644, manifest),
            (".gitignore", 0o644, "git-only\n"),
            (".npmignore", 0o644, "npm-only\n"),
            ("tool", 0o755, "first"),
            ("tool", 0o644, "last"),
            ("data", 0o644, "old"),
            ("data", 0o755, "new"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_mode(mode);
            header.set_size(body.len() as u64);
            writer
                .append_data(&mut header, format!("repo/{name}"), body.as_bytes())
                .unwrap();
        }
        let bytes = writer.into_inner().unwrap().finish().unwrap();
        let pin = modpkg_ssri::from_data(&bytes, "sha512")
            .unwrap()
            .to_string();
        let reference = root.join("reference");
        let oracle = std::env::var_os("MODPKG_NPM_ORACLE");
        if let Some(path) = &oracle {
            let archive = root.join("snapshot.tgz");
            fs::write(&archive, &bytes).unwrap();
            let script =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hosted-archive.cjs");
            let result = Command::new("node")
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", root)
                .arg(script)
                .arg(fs::canonicalize(path).unwrap())
                .arg(archive)
                .arg(&reference)
                .arg(&pin)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
        }
        let list = |path: &Path, pkg: &Value, global: Option<&Path>| {
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            for (name, content) in [
                ("tool", "last"),
                ("data", "new"),
                (".gitignore", "git-only\n"),
                (".npmignore", "npm-only\n"),
            ] {
                let actual = path.join(name);
                assert_eq!(fs::read_to_string(&actual).unwrap(), content);
                if oracle.is_some() {
                    let expected = reference.join(name);
                    assert_eq!(fs::read(&actual).unwrap(), fs::read(&expected).unwrap());
                    assert_eq!(mode(&actual), mode(&expected));
                }
            }
            assert_ne!(mode(&path.join("tool")) & 0o100, 0);
            assert_eq!(mode(&path.join("data")) & 0o111, 0);
            packlist_with_global(path, pkg, global)
        };
        let cfg = Config::default();
        let registry = origins();
        let resolved = format!("{url}#{head}");
        let mut git = GitFetcher::from_hosted_archive(
            &cfg,
            &registry,
            &format!("localhost:repo/x#{head}"),
            |_| url.strip_prefix("git+").map(str::to_owned),
            HostedArchive {
                resolved: &resolved,
                data: &bytes,
                integrity: &pin,
            },
            &list,
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        git.extract(out.path()).unwrap();
        assert_eq!(fs::read(out.path().join("tool")).unwrap(), b"last");
        assert_eq!(fs::read(out.path().join("data")).unwrap(), b"new");
    }

    // npm/pacote lib/git.js #clone passes allowGitIgnore to RemoteFetcher.
    #[test]
    fn hosted_gzip_members_preserve_both_ignores_until_packlist() {
        use flate2::{Compression, write::GzEncoder};
        use modpkg_pacote::git::{HostedArchive, HostedResponse};
        use std::{cell::Cell, io::Write};

        fn gzip(data: &[u8]) -> Vec<u8> {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        }

        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        let url = local(root);
        add(root, "keep.js", "keep");
        add(root, "drop.js", "drop");
        add(root, ".gitignore", "keep.js\n");
        add(root, ".npmignore", "drop.js\n");
        let head = commit(root, r#"{"name":"repo","version":"1.0.0"}"#);
        git(
            root,
            &["archive", "--prefix=repo/", "-o", "snapshot.tar", "HEAD"],
        );
        let tar = fs::read(root.join("snapshot.tar")).unwrap();
        let raw = format!("localhost:repo/x#{head}");
        let resolved = format!("{url}#{head}");
        let cfg = Config::default();
        let registry = origins();
        let calls = Cell::new(0);
        let list = |path: &Path, pkg: &Value, global: Option<&Path>| {
            calls.set(calls.get() + 1);
            assert_eq!(fs::read(path.join(".gitignore")).unwrap(), b"keep.js\n");
            assert_eq!(fs::read(path.join(".npmignore")).unwrap(), b"drop.js\n");
            packlist_with_global(path, pkg, global)
        };
        let local_out = tempfile::tempdir().unwrap();
        let no_run = |_: &Path, _: &Value| -> io::Result<()> { panic!("unexpected preparation") };
        GitFetcher::new(&cfg, &spec(&resolved))
            .unwrap()
            .with_preparer(&no_run, &list)
            .extract(local_out.path())
            .unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(fs::read(local_out.path().join("keep.js")).unwrap(), b"keep");
        assert!(!local_out.path().join("drop.js").exists());

        let split = [gzip(&tar[..201]), gzip(&[]), gzip(&tar[201..])].concat();
        let plain = tempfile::tempdir().unwrap();
        modpkg_pacote::extract(&split, plain.path()).unwrap();
        assert!(!plain.path().join(".gitignore").exists());
        assert_eq!(
            fs::read(plain.path().join(".npmignore")).unwrap(),
            b"drop.js\n"
        );

        let mut damaged = gzip(&[]);
        let crc = damaged.len() - 8;
        damaged[crc] ^= 1;
        let bad = [gzip(&tar), damaged].concat();
        for (bytes, valid) in [(&split, true), (&bad, false)] {
            // Integrity authenticates the exact transport bytes, including
            // the deliberately invalid second member in the rejection case.
            let pin = modpkg_ssri::from_data(bytes, "sha512").unwrap().to_string();
            let mut source = GitFetcher::from_hosted_response(
                &cfg,
                &registry,
                &raw,
                |_| url.strip_prefix("git+").map(str::to_owned),
                HostedResponse::Archive(HostedArchive {
                    resolved: &resolved,
                    data: bytes,
                    integrity: &pin,
                }),
                &list,
            )
            .unwrap();
            calls.set(0);
            let out = tempfile::tempdir().unwrap();
            let result = source.extract(out.path());
            if valid {
                result.unwrap();
                assert_eq!(calls.get(), 1);
                assert_eq!(fs::read(out.path().join("keep.js")).unwrap(), b"keep");
                assert!(!out.path().join("drop.js").exists());
            } else {
                assert!(result.is_err());
                assert_eq!(calls.get(), 0);
                assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);
            }
        }
    }

    // npm/pacote test/git.js:607. A checkout contains the original ignore
    // file. Only the final package must exclude it.
    #[test]
    fn hosted_archive_preserves_gitignore_for_preparation() {
        use modpkg_pacote::git::HostedArchive;
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let url = local(&repo);
        add(&repo, ".gitignore", "unused.js\n");
        add(&repo, "index.js", "module.exports = 42");
        let pkg = json!({
            "name":"prepare-requires-gitignore","version":"1.2.3",
            "scripts":{"prepare":"test -f .gitignore && touch prepare_ran_successfully"}
        });
        let head = commit(&repo, &pkg.to_string());
        git(
            &repo,
            &[
                "archive",
                "--format=tar.gz",
                "--prefix=repo/",
                "-o",
                "../source.tgz",
                "HEAD",
            ],
        );
        let (origin, worker) = archive_service(tmp.path(), 1);
        let bytes = modpkg_npm_registry_fetch::get_remote(
            &format!("{origin}/prepare-requires-gitignore-1.2.3.tgz"),
            &Config::default(),
        )
        .unwrap();
        worker.join().unwrap();
        assert_eq!(bytes, fs::read(tmp.path().join("source.tgz")).unwrap());
        let digest = modpkg_ssri::from_data(&bytes, "sha512")
            .unwrap()
            .to_string();
        let cfg = Config::default();
        let registry = origins();
        let raw = format!("localhost:foo/y#{head}");
        let resolved = format!("{url}#{head}");
        let target =
            |_: &modpkg_hosted_git_info::GitHost| url.strip_prefix("git+").map(str::to_owned);
        let archive = || HostedArchive {
            resolved: &resolved,
            data: &bytes,
            integrity: &digest,
        };
        let mut source = GitFetcher::from_hosted_archive(
            &cfg,
            &registry,
            &raw,
            target,
            archive(),
            &packlist_with_global,
        )
        .unwrap();
        assert!(source.manifest().unwrap_err().contains("ENOTSUP"));
        let run = |dir: &Path, package: &Value| -> io::Result<()> {
            assert_eq!(package, &pkg);
            let mut opts = RunOptions::new(dir, "prepare");
            opts.script_shell = Some("/bin/sh".into());
            assert_eq!(run_script_pkg(&opts, package)?.code, 0);
            Ok(())
        };
        let out = tempfile::tempdir().unwrap();
        source
            .with_preparer(&run, &packlist_with_global)
            .extract(out.path())
            .unwrap();
        let mut names = fs::read_dir(out.path())
            .unwrap()
            .map(|item| item.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(
            names,
            ["index.js", "package.json", "prepare_ran_successfully"]
        );

        let wrong_origin = format!("{url}-other#{head}");
        let wrong_commit = format!("{url}#{}", "0".repeat(40));
        for bad in [&wrong_origin, &wrong_commit] {
            let result = GitFetcher::from_hosted_archive(
                &cfg,
                &registry,
                &raw,
                target,
                HostedArchive {
                    resolved: bad,
                    ..archive()
                },
                &packlist_with_global,
            );
            assert!(matches!(result, Err(e) if e.starts_with("EGITCHECKOUT")));
        }
        let corrupt = b"not an archive";
        let corrupt_digest = modpkg_ssri::from_data(corrupt, "sha512")
            .unwrap()
            .to_string();
        for pin in [&digest, &corrupt_digest] {
            let result = GitFetcher::from_hosted_archive(
                &cfg,
                &registry,
                &raw,
                target,
                HostedArchive {
                    data: corrupt,
                    integrity: pin,
                    ..archive()
                },
                &packlist_with_global,
            );
            if pin == &digest {
                assert!(matches!(result, Err(e) if e.starts_with("EINTEGRITY")));
            } else {
                let never = |_: &Path, _: &Value| -> io::Result<()> {
                    panic!("invalid archive reached preparation")
                };
                let mut source = result.unwrap().with_preparer(&never, &packlist_with_global);
                assert!(source.manifest().is_err());
            }
        }
    }

    #[test]
    fn explicit_secondary_when_primary_is_missing() {
        let repo = tempfile::tempdir().unwrap();
        let url = local(repo.path());
        let sha = commit(repo.path(), r#"{"name":"repo","version":"1.0.0"}"#);
        let cfg = Config::default();
        let registry = origins();
        let mut source = GitFetcher::from_hosted_targets(
            &cfg,
            &registry,
            "localhostssh:repo/x",
            |host| {
                assert_eq!(host.provider, "localhostssh");
                Ok(None)
            },
            |host| {
                assert_eq!(host.user.as_deref(), Some("repo"));
                assert_eq!(host.project, "x");
                url.strip_prefix("git+").map(str::to_owned)
            },
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let result = source.extract(out.path()).unwrap();
        assert_eq!(result["resolved"], format!("{url}#{sha}"));
        let bytes = fs::read(out.path().join("package.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"name":"repo", "version":"1.0.0"})
        );
    }

    // npm/pacote test/git.js:592. Only the mock provider determines the
    // transport. No credentials, live endpoint or SSH process is involved.
    #[test]
    fn failed_primary_extraction_never_uses_the_alternate() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("no-repo-here");
        let url = url::Url::from_file_path(&missing).unwrap().to_string();
        let registry = origins();
        let cfg = Config::default();
        let shortcut = "localhosthttps:no-repo-here/x";
        let mut source = GitFetcher::from_hosted_targets(
            &cfg,
            &registry,
            shortcut,
            |host| {
                assert_eq!(host.render("shortcut", true, true), shortcut);
                Ok(Some(url.clone()))
            },
            |_| panic!("a failing primary must not change transport"),
        )
        .unwrap();
        let dest = tempfile::tempdir().unwrap();
        let error = source.extract(dest.path()).unwrap_err();
        assert_eq!(error, "EGIT: An unknown git error occurred");
        assert!(source.resolved_sha().is_none());
        assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);

        // Inspect the same local ls-remote failure at the git boundary.
        // The public pacote error deliberately omits command arguments.
        let failure = modpkg_git::revs(&url, true).unwrap_err();
        let details = failure
            .get_ref()
            .unwrap()
            .downcast_ref::<modpkg_git::GitFailure>()
            .unwrap();
        assert_eq!(details.args[0], "--no-replace-objects");
        assert!(
            details
                .args
                .ends_with(&["ls-remote".into(), "--".into(), url.into()])
        );
    }

    #[test]
    fn provider_failures_are_terminal() {
        use modpkg_git::GitError;
        let cfg = Config::default();
        let registry = origins();
        for error in [GitError::Connection, GitError::Pathspec, GitError::Unknown] {
            let result = GitFetcher::from_hosted_targets(
                &cfg,
                &registry,
                "localhost:repo/x",
                |_| Err(error),
                |_| panic!("failed primary must not change transport"),
            );
            assert!(matches!(result, Err(message) if message == error.class_name()));
        }
        let result = GitFetcher::from_hosted_targets(
            &cfg,
            &registry,
            "localhost:repo/x",
            |_| Ok(Some("file://unexpected/repo".to_owned())),
            |_| panic!("invalid primary must not change transport"),
        );
        assert!(result.is_err());
    }

    fn archive_service(base: &Path, count: usize) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let base = base.to_owned();
        let worker = std::thread::spawn(move || {
            use std::time::{Duration, Instant};
            listener.set_nonblocking(true).unwrap();
            for index in 0..count {
                let deadline = Instant::now() + Duration::from_secs(8);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "missing archive request {index}");
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("accept archive request: {err}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                let timeout = Some(Duration::from_secs(4));
                stream.set_read_timeout(timeout).unwrap();
                stream.set_write_timeout(timeout).unwrap();
                let mut buf = [0; 4096];
                let mut used = 0;
                while !buf[..used].ends_with(b"\r\n\r\n") {
                    let n = stream.read(&mut buf[used..]).unwrap();
                    assert_ne!(n, 0);
                    used += n;
                }
                let request = std::str::from_utf8(&buf[..used]).unwrap();
                assert!(!request.to_ascii_lowercase().contains("authorization:"));
                let path = request.split_ascii_whitespace().nth(1).unwrap();
                let (status, data) = match path {
                    "/repo-HEAD.tgz" | "/repo-1.0.0.tgz" => {
                        ("200 OK", fs::read(base.join(&path[1..])).unwrap())
                    }
                    "/not-tar.tgz" => ("200 OK", b"this is not a gzipped tarball tho".to_vec()),
                    "/prepare-requires-gitignore-1.2.3.tgz" => {
                        ("200 OK", fs::read(base.join("source.tgz")).unwrap())
                    }
                    _ => ("404 Not Found", b"not found".to_vec()),
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                )
                .unwrap();
                stream.write_all(&data).unwrap();
            }
        });
        (origin, worker)
    }

    #[test]
    fn hosted_service() {
        use modpkg_npm_registry_fetch::get_remote;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        create_repo(base);
        let (origin, worker) = archive_service(base, 4);
        let cfg = Config::default();
        for filename in ["repo-HEAD.tgz", "repo-1.0.0.tgz"] {
            let data = get_remote(&format!("{origin}/{filename}"), &cfg).unwrap();
            assert_eq!(data, fs::read(base.join(filename)).unwrap());
        }
        let non_tar = get_remote(&format!("{origin}/not-tar.tgz"), &cfg).unwrap();
        assert_eq!(non_tar, b"this is not a gzipped tarball tho");
        let missing = get_remote(&format!("{origin}/missing"), &cfg).unwrap_err();
        assert!(missing.to_string().starts_with("E404"));
        worker.join().unwrap();
    }

    // npm/pacote test/git.js:646,653,669. A real HTTP response and the same
    // numeric status from a different client must select the same commit.
    #[test]
    fn recover_unavailable_hosted_archives() {
        use modpkg_npm_registry_fetch::errors::HttpError;
        use modpkg_pacote::git::{HostedArchive, HostedResponse};
        let repo = tempfile::tempdir().unwrap();
        let url = local(repo.path());
        let head = commit(repo.path(), r#"{"name":"repo","version":"1.0.0"}"#);
        commit(repo.path(), r#"{"name":"repo","version":"2.0.0"}"#);
        let registry = origins();
        let cfg = Config::default();
        let raw = format!("localhost:repo/x#{head}");
        let resolved = format!("{url}#{head}");
        let (origin, worker) = archive_service(repo.path(), 1);
        let missing =
            modpkg_npm_registry_fetch::get_remote(&format!("{origin}/not-found.tgz"), &cfg)
                .unwrap_err();
        worker.join().unwrap();
        let http = missing
            .get_ref()
            .unwrap()
            .downcast_ref::<HttpError>()
            .unwrap();
        let data = b"this is not a gzipped tarball tho";
        let digest = modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
        for response in [
            HostedResponse::from_http_error(&resolved, http),
            HostedResponse::Http {
                resolved: &resolved,
                status: 404,
            },
            HostedResponse::Archive(HostedArchive {
                data,
                resolved: &resolved,
                integrity: &digest,
            }),
        ] {
            let mut source = GitFetcher::from_hosted_response(
                &cfg,
                &registry,
                &raw,
                |_| url.strip_prefix("git+").map(str::to_owned),
                response,
                &packlist_with_global,
            )
            .unwrap();
            let out = tempfile::tempdir().unwrap();
            let result = source.extract(out.path()).unwrap();
            assert_eq!(result["resolved"], resolved);
            let pkg: Value =
                serde_json::from_slice(&fs::read(out.path().join("package.json")).unwrap())
                    .unwrap();
            assert_eq!(pkg["version"], "1.0.0");
        }
    }

    // npm/pacote test/git.js:679. A valid repository is available but must
    // never mask a digest mismatch or a different archive's pinned origin.
    #[test]
    fn reject_non_retriable_hosted_archive_errors() {
        use modpkg_pacote::git::{HostedArchive, HostedResponse};
        let repo = tempfile::tempdir().unwrap();
        let url = local(repo.path());
        let head = commit(repo.path(), r#"{"name":"repo","version":"1.0.0"}"#);
        let registry = origins();
        let cfg = Config::default();
        let raw = format!("localhost:repo/x#{head}");
        let resolved = format!("{url}#{head}");
        let other = format!("{url}-other#{head}");
        let digest = modpkg_ssri::from_data(b"expected", "sha512")
            .unwrap()
            .to_string();
        for (response, code) in [
            (
                HostedResponse::Archive(HostedArchive {
                    data: b"wrong archive",
                    resolved: &resolved,
                    integrity: &digest,
                }),
                "EINTEGRITY",
            ),
            (
                HostedResponse::Http {
                    resolved: &other,
                    status: 404,
                },
                "EGITCHECKOUT",
            ),
            (
                HostedResponse::Http {
                    resolved: &resolved,
                    status: 403,
                },
                "E403",
            ),
        ] {
            let result = GitFetcher::from_hosted_response(
                &cfg,
                &registry,
                &raw,
                |_| url.strip_prefix("git+").map(str::to_owned),
                response,
                &packlist_with_global,
            );
            assert!(matches!(result, Err(e) if e.starts_with(code)));
        }
    }
}

// npm/pacote test/git.js registers a provider only for these requests.
// The mock resolves to a private file repository instead of adding git://
// support to the transport policy.
mod custom_host {
    use super::*;
    use modpkg_hosted_git_info::{Host, HostRegistry};

    fn hosts() -> HostRegistry {
        let mut registry = HostRegistry::default();
        registry.add_host(Host {
            provider: "localhost",
            domain: "localhost",
            protocols: &["git+https", "git+ssh"],
            extract: |_| None,
        });
        registry
    }

    #[test]
    fn missing_fetch_targets() {
        let config = Config::default();
        let registry = hosts();
        let remote = "localhost:repo/x";
        let pin = format!("{remote}#{}", "a".repeat(40));
        let fetch = |raw: &str| GitFetcher::from_hosted(&config, &registry, raw, |_| None);
        let error = fetch(remote)
            .and_then(|mut f| f.resolve().map(str::to_owned))
            .unwrap_err();
        assert_eq!(error, format!("No git url for {remote}"));
        let dir = tempfile::tempdir().unwrap();
        let error = fetch(&pin)
            .and_then(|mut f| f.extract(dir.path()))
            .unwrap_err();
        assert_eq!(error, format!("No git url for {remote}"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    // npm/pacote test/git.js:577. Only the synthetic provider sees the
    // fixture URL. Its HTTPS template supplies a local checkout to Git.
    #[test]
    fn hosted_https_template_and_shortcut() {
        let mut registry = HostRegistry::default();
        registry.add_host(Host {
            provider: "localhosthttps",
            domain: "127.0.0.1",
            protocols: &["git+https", "git+ssh", "git"],
            extract: |url| {
                if url.username().is_empty() || url.password().is_none() {
                    return None;
                }
                Some(modpkg_hosted_git_info::Coordinates {
                    user: Some(url.path().strip_prefix('/')?.into()),
                    project: "x".into(),
                    committish: None,
                })
            },
        });
        let input = "git+https://user:pass@127.0.0.1/repo";
        let host = registry.from_url(input).unwrap();
        let shortcut = host.render("shortcut", false, false);
        assert_eq!(shortcut, "localhosthttps:repo/x");
        assert_eq!(
            modpkg_pacote::git::repo_url(&host),
            "git+https://127.0.0.1/repo/x.git"
        );

        let dir = tempfile::tempdir().unwrap();
        let url = local(dir.path());
        let head = commit(dir.path(), r#"{"name":"repo","version":"1.0.0"}"#);
        let cfg = Config::default();
        let mut source = GitFetcher::from_hosted_targets(
            &cfg,
            &registry,
            &shortcut,
            |target| {
                assert_eq!(target.provider, host.provider);
                assert_eq!(target.user, host.user);
                assert_eq!(target.project, host.project);
                Ok(url.strip_prefix("git+").map(str::to_owned))
            },
            |_| panic!("unexpected SSH template"),
        )
        .unwrap();
        assert_eq!(source.resolve().unwrap(), format!("{url}#{head}"));
    }

    #[test]
    fn hosted_shorthand_pin() {
        let dir = tempfile::tempdir().unwrap();
        let url = local(dir.path());
        let head = commit(dir.path(), r#"{"name":"repo","version":"1.0.0"}"#);
        let cfg = Config::default();
        let registry = hosts();
        let mut fetcher = GitFetcher::from_hosted(&cfg, &registry, "localhost:repo/x", |host| {
            assert_eq!(host.provider, "localhost");
            assert_eq!(host.user.as_deref(), Some("repo"));
            assert_eq!(host.project, "x");
            assert!(host.committish.is_none());
            url.strip_prefix("git+").map(str::to_owned)
        })
        .unwrap();
        assert!(fetcher.resolved_sha().is_none());
        let resolved = fetcher.resolve().unwrap().to_owned();
        assert_eq!(resolved, format!("{url}#{head}"));
        assert!(matches_origin(&spec(&url), &resolved));
        let manifest = fetcher.manifest().unwrap();
        assert_eq!(manifest["_resolved"], resolved);
        assert_eq!(manifest["_from"], "localhost:repo/x");
    }

    #[test]
    fn hosted_ancestor_matches_direct_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let url = local(dir.path());
        let mut pins = Vec::new();
        for n in 0..4 {
            let manifest = serde_json::json!({"name":"repo","version":format!("1.0.{n}")});
            pins.push(commit(dir.path(), &manifest.to_string()));
        }
        let cfg = Config::default();
        let registry = hosts();
        let selector = "localhost:repo/x#HEAD~3";
        let mut hosted = GitFetcher::from_hosted(&cfg, &registry, selector, |host| {
            assert_eq!(host.committish.as_deref(), Some("HEAD~3"));
            url.strip_prefix("git+").map(str::to_owned)
        })
        .unwrap();
        let mut direct = GitFetcher::new(&cfg, &spec(&format!("{url}#HEAD~3"))).unwrap();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let result = hosted.extract(a.path()).unwrap();
        assert_eq!(result["resolved"], format!("{url}#{}", pins[0]));
        let sha = result["resolved"]
            .as_str()
            .unwrap()
            .split_once('#')
            .unwrap()
            .1;
        assert_eq!(sha.len(), 40);
        assert!(sha.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(result["resolved"], format!("{url}#{}", pins[3]));
        let direct_result = direct.extract(b.path()).unwrap();
        assert_eq!(result["from"], selector);
        assert_eq!(direct_result["from"], format!("{url}#HEAD~3"));
        assert_eq!(result["resolved"], direct_result["resolved"]);
        assert_eq!(result["integrity"], direct_result["integrity"]);
        assert_eq!(hosted.manifest().unwrap()["_from"], selector);
        assert_eq!(
            fs::read(a.path().join("package.json")).unwrap(),
            fs::read(b.path().join("package.json")).unwrap()
        );
    }

    #[test]
    fn provider_is_scoped_and_targets_keep_transport_checks() {
        let cfg = Config::default();
        let registry = hosts();
        let empty = HostRegistry::default();
        for (scope, input) in [
            (&empty, "localhost:repo/x"),
            (&registry, "localhost:user@repo/x"),
            (&registry, "localhost:repo/../x"),
            (&registry, "localhost:repo/%2Fx"),
        ] {
            assert!(
                GitFetcher::from_hosted(&cfg, scope, input, |_| panic!("unexpected target"))
                    .is_err()
            );
        }
        for raw in [
            "git://127.0.0.1/repo",
            "https://user:secret@example.invalid/repo",
            "https://example.invalid/repo#other",
            "file://server/repo",
        ] {
            let result =
                GitFetcher::from_hosted(&cfg, &registry, "localhost:repo/x", |_| Some(raw.into()));
            let Err(error) = result else {
                panic!("invalid transport accepted");
            };
            assert!(!error.contains("secret"));
        }
    }
}

// Native equivalent of npm/pacote test/git.js and test/fixtures/npm-mock.js.
// Resolve only the two URLs we created, never a general manifest command.
mod preparation_cycles {
    use super::*;
    use modpkg_npm_packlist::packlist_with_global;
    use modpkg_pacote::git::preparation_context;
    use serde_json::{Value, json};
    use std::io;

    fn pair(base: &Path) -> [String; 2] {
        let repo = [base.join("cycle-a"), base.join("cycle-b")];
        let urls = repo.each_ref().map(|dir| {
            fs::create_dir(dir).unwrap();
            local(dir)
        });
        for (i, dir) in repo.iter().enumerate() {
            let name = if i == 0 { "cycle-a" } else { "cycle-b" };
            let other = if i == 0 { "cycle-b" } else { "cycle-a" };
            let mut package = json!({
                "name":name,"version":"0.0.0","description":"just some random thing",
                "dependencies":{(other):urls[1-i]},"scripts":{"prepare":"echo this is fine"}
            });
            commit(dir, &package.to_string());
            package["version"] = "1.0.0".into();
            commit(dir, &package.to_string());
            git(dir, &["tag", "-a", "v1.0.0", "-m", "1.0.0"]);
        }
        urls
    }

    #[test]
    fn create_cycle() {
        let tmp = tempfile::tempdir().unwrap();
        let urls = pair(tmp.path());
        for (i, url) in urls.iter().enumerate() {
            let cfg = Config::default();
            let pin = resolve(&cfg, &spec(url)).unwrap();
            let tag = resolve(&cfg, &spec(&format!("{url}#v1.0.0"))).unwrap();
            assert_eq!(pin, tag);
            let other = if i == 0 { "cycle-b" } else { "cycle-a" };
            let check = |_: &Path, pkg: &Value| {
                assert_eq!(pkg["dependencies"][other], urls[1 - i]);
                Ok(())
            };
            let mut fetch = GitFetcher::new(&cfg, &spec(url))
                .unwrap()
                .with_preparer(&check, &packlist_with_global);
            assert_eq!(fetch.manifest().unwrap()["version"], "1.0.0");
        }
    }

    // npm/pacote test/git.js:738. The log-only helper belongs to the
    // fixture, never to either cloned repository. The Rust callback
    // handles nested fetches and uses only the two approved local URLs.
    #[cfg(unix)]
    fn capture(
        ctx: &modpkg_pacote::git::PreparationContext,
        cwd: &Path,
        parent: &Path,
    ) -> io::Result<Value> {
        let helper = parent.parent().unwrap().join("installer.sh");
        let mut child = Command::new("/bin/sh");
        child
            .env_clear()
            .env("npm_config_global", "true")
            .arg(&helper);
        ctx.configure_install(&mut child, cwd);
        let output = child.output()?;
        assert!(output.status.success(), "{output:?}");
        let data = String::from_utf8(output.stdout).unwrap();
        let mut fields = data.split_terminator('\0');
        assert_eq!(fields.next(), Some("false"));
        let checkout = fields.next().unwrap();
        assert_eq!(Path::new(checkout), cwd);
        let chain: Vec<_> = fields.next().unwrap().split('\n').collect();
        assert_eq!(chain, ctx.no_prepare);
        let mut argv = vec![child.get_program().to_str().unwrap()];
        argv.extend(fields);
        assert_eq!(argv[0], "/bin/sh");
        assert_eq!(Path::new(argv[1]), helper);
        assert_eq!(argv[2], "install");
        assert!(argv.contains(&"--global=false"));
        Ok(json!({"argv":argv, "cwd":checkout, "noPrepare":chain}))
    }

    fn extract(
        cfg: &Config,
        parent: &Path,
        urls: &[String; 2],
        index: usize,
        dest: &Path,
        depth: usize,
        parallel: bool,
    ) -> io::Result<Value> {
        assert!(depth <= 2, "cycle continued past the repeated commit");
        let run = |cwd: &Path, package: &Value| {
            let ctx = preparation_context(cfg).unwrap();
            assert_eq!(ctx.no_prepare.len(), depth + 1);
            #[cfg(unix)]
            let log = capture(&ctx, cwd, parent)?;
            #[cfg(not(unix))]
            let log = {
                let mut args = ctx.install.npm_install_cmd.clone();
                args.extend_from_slice(&ctx.install.npm_cli_config);
                json!({"argv":args,"cwd":cwd,"noPrepare":&ctx.no_prepare})
            };
            fs::write(cwd.join("log"), log.to_string())?;
            let other = if index == 0 { "cycle-b" } else { "cycle-a" };
            assert_eq!(package["dependencies"][other], urls[1 - index]);
            let child = cwd.join(other);
            fs::create_dir(&child)?;
            let nested = || extract(cfg, parent, urls, 1 - index, &child, depth + 1, parallel);
            if parallel {
                std::thread::scope(|pool| {
                    pool.spawn(|| {
                        assert!(preparation_context(cfg).is_none());
                        let result = ctx.scope(nested);
                        assert!(preparation_context(cfg).is_none());
                        result
                    })
                    .join()
                    .unwrap()
                })?;
            } else {
                nested()?;
            }
            Ok(())
        };
        // Re-enter the first commit by an alias. The guard must compare
        // resolved commits instead of the raw dependency strings.
        let requested = if parallel && depth == 2 {
            format!("{}#v1.0.0", urls[index])
        } else {
            urls[index].clone()
        };
        GitFetcher::new(cfg, &spec(&requested))
            .map_err(io::Error::other)?
            .with_preparer_in(parent, &run, &packlist_with_global)
            .extract(dest)
            .map_err(io::Error::other)
    }

    fn read(dir: &Path, file: &str) -> Value {
        serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap()
    }

    #[test]
    fn cyclic_git_preparation_stops_at_reentry() {
        check_cycle(false);
    }

    #[test]
    fn cyclic_preparation_across_workers_and_aliases() {
        check_cycle(true);
    }

    fn check_cycle(parallel: bool) {
        let tmp = tempfile::tempdir().unwrap();
        let urls = pair(tmp.path());
        let parent = tmp.path().join("cache/tmp");
        fs::create_dir_all(&parent).unwrap();
        #[cfg(unix)]
        let parent = parent.canonicalize().unwrap();
        #[cfg(unix)]
        fs::write(
            parent.parent().unwrap().join("installer.sh"),
            r#"printf '%s\000' "$npm_config_global" "$PWD" "$_PACOTE_NO_PREPARE_" "$0" "$@"
"#,
        )
        .unwrap();
        let cfg = Config::default();
        for (index, name, other) in [(0, "cycle-a", "cycle-b"), (1, "cycle-b", "cycle-a")] {
            let out = tempfile::tempdir().unwrap();
            let root = out.path();
            let result = extract(&cfg, &parent, &urls, index, root, 0, parallel).unwrap();
            let log = read(root, "log");
            assert_eq!(log["noPrepare"], json!([result["resolved"]]));
            let argv = log["argv"].as_array().unwrap();
            #[cfg(unix)]
            {
                assert_eq!(argv[0], "/bin/sh");
                assert_eq!(
                    argv[1],
                    json!(parent.parent().unwrap().join("installer.sh"))
                );
                assert_eq!(argv[2], "install");
            }
            #[cfg(not(unix))]
            assert_eq!(argv[0], "install");
            assert!(argv.iter().any(|arg| arg == "--global=false"));
            let cwd = Path::new(log["cwd"].as_str().unwrap());
            assert_eq!(cwd.parent(), Some(parent.as_path()));
            let folder = cwd.file_name().unwrap().to_str().unwrap();
            let suffix = folder.strip_prefix("git-clone").unwrap();
            assert!((6..=8).contains(&suffix.len()));
            assert!(suffix.bytes().all(|c| c.is_ascii_alphanumeric()));
            let inner = root.join(other);
            let child_log = read(&inner, "log");
            let second = resolve(&cfg, &spec(&urls[1 - index])).unwrap();
            assert_eq!(child_log["noPrepare"], json!([result["resolved"], second]));
            let repeated = inner.join(name);
            assert_eq!(read(&repeated, "package.json"), read(root, "package.json"));
            assert!(!repeated.join("log").exists());
            assert!(!repeated.join(other).join("package.json").exists());
            assert!(preparation_context(&cfg).is_none());
            assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
        }
    }
}
