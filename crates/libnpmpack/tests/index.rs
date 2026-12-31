//! Directory, lifecycle and fetch cases from npm/cli workspaces/libnpmpack/test/index.js.
use modpkg_config::Config;
use modpkg_libnpmpack::{Options, Package, Source};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    time::Duration,
};

fn config(dir: &Path, values: &[(&str, &str)]) -> Config {
    let env = BTreeMap::from([
        ("PREFIX".into(), dir.display().to_string()),
        ("HOME".into(), dir.display().to_string()),
    ]);
    let cli = values
        .iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    Config::load_from(dir, &env, &cli, None).unwrap()
}

fn options(dir: &Path) -> Options {
    Options {
        destination: dir.to_owned(),
        dry_run: true,
        ignore_scripts: false,
        foreground: false,
        workspace_prefix: None,
        global_ignore_file: None,
    }
}
fn local(spec: &str, dir: &Path, cfg: &Config, opts: &Options) -> Result<Value, String> {
    Source::load(spec, dir, cfg, |_, _, _, _| {
        panic!("unexpected registry fetch")
    })?
    .pack(opts, &[])
}
fn manifest(dir: &Path, scripts: Value) {
    fs::write(
        dir.join("package.json"),
        json!({"name":"my-cool-pkg","version":"1.0.0","scripts":scripts}).to_string(),
    )
    .unwrap();
}

#[test]
fn default_directory_and_silent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({}));
    for spec in [".", "file:", "file:.", root.to_str().unwrap()] {
        for allow in ["none", "root"] {
            let cfg = config(root, &[("allow-directory", allow)]);
            let result = local(spec, root, &cfg, &options(root)).unwrap();
            assert_eq!(result["filename"], "my-cool-pkg-1.0.0.tgz");
            assert_eq!(result["entryCount"], 1);
            assert!(!root.join("my-cool-pkg-1.0.0.tgz").exists());
        }
    }
}

// npm/cli 7acc3775 pacote/lib/util/tar-create-options.js and
// node-tar mode-fix.js apply portable mode after marking explicit bins.
#[cfg(unix)]
#[test]
fn portable_modes_retain_private_reads_and_executable_bits() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"demo","version":"1.0.0","bin":{"demo":"bin.js"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let cases = [
        ("private", 0o600, 0o600),
        ("shared", 0o640, 0o640),
        ("writable", 0o666, 0o644),
        ("exec", 0o710, 0o710),
        ("bin.js", 0o600, 0o711),
    ];
    for (name, mode, _) in cases {
        let path = root.join(name);
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    }
    let package = Package::load(root).unwrap();
    let archive = package.archive(&options(root), &[]).unwrap();
    let inspected = modpkg_libnpmpack::inspect(&archive.data).unwrap();
    assert_eq!(inspected["files"], archive.contents["files"]);
    let files = inspected["files"].as_array().unwrap();
    for (name, _, expected) in cases {
        let file = files.iter().find(|file| file["path"] == name).unwrap();
        assert_eq!(file["mode"], expected, "{name}");
    }
}

// npm/cli 7acc3775 workspaces/libnpmpack/test/index.js "packs from local
// directory" and "writes tarball to file when dryRun === false". The
// libnpmpack and pacote hook environments do not require a CLI command.
#[cfg(unix)]
#[test]
fn directory_pack_assigns_tarball_metadata_by_lifecycle_event() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let command = concat!(
        r#"printf '%s\n' "$npm_package_resolved" "$npm_package_from" "#,
        r#""$npm_package_integrity" >"$npm_lifecycle_event""#,
    );
    manifest(
        &root,
        json!({"prepack": command, "prepare": command, "postpack": command}),
    );
    let package = Package::load(&root).unwrap();
    let contents = package.pack(&options(&root)).unwrap();
    let read = |event: &str| fs::read_to_string(root.join(event)).unwrap();
    let path = root.display();
    let inherited = std::env::var("npm_package_resolved").unwrap_or_default();
    assert_eq!(read("prepack").lines().next(), Some(inherited.as_str()));
    let from = std::env::var("npm_package_from").unwrap_or_default();
    assert_eq!(read("prepare"), format!("{path}\n{from}\nnull\n"));
    let integrity = contents["integrity"].as_str().unwrap();
    let source = path.to_string().replace('\\', "/");
    let post = format!("{path}\nfile:{source}\n{integrity}\n");
    assert_eq!(read("postpack"), post);
}

// npm/cli 7acc3775 workspaces/libnpmpack/lib/index.js passes pkg: manifest
// to both hooks. pacote/lib/dir.js reads the new bin for prepare.
#[test]
fn prepack_and_postpack_share_the_original_normalized_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (pre, prepare, post) = if cfg!(windows) {
        (
            "echo %npm_package_bin_demo%>pre && copy /Y after.json package.json",
            "echo %npm_package_bin_demo%>prep",
            "echo %npm_package_bin_demo%>post",
        )
    } else {
        (
            "echo $npm_package_bin_demo >pre && cp after.json package.json",
            "echo $npm_package_bin_demo >prep",
            "echo $npm_package_bin_demo >post",
        )
    };
    let mut pkg = json!({
        "name":"demo", "version":"1.0.0", "bin":"./old.js",
        "scripts":{"prepack":pre,"prepare":prepare,"postpack":post}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    pkg["bin"] = json!("./new.js");
    fs::write(root.join("after.json"), pkg.to_string()).unwrap();
    for file in ["old.js", "new.js"] {
        fs::write(root.join(file), "").unwrap();
    }

    let package = Package::load(root).unwrap();
    let archive = package.archive(&options(root), &[]).unwrap();
    assert_eq!(archive.manifest["bin"], "./new.js");
    for (file, bin) in [("pre", "old.js"), ("prep", "new.js"), ("post", "old.js")] {
        assert_eq!(fs::read_to_string(root.join(file)).unwrap().trim(), bin);
    }
}

// npm/cli 7acc3775 pacote/lib/dir.js #prepareDir uses the normalized
// directories.bin entries from @npmcli/package-json's binDir step.
#[cfg(unix)]
#[test]
fn directory_bins_reach_all_hooks_without_changing_tar_modes() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let command = "echo $npm_package_bin_demo >$npm_lifecycle_event";
    let pkg = json!({
        "name":"demo", "version":"1.0.0", "directories":{"bin":"tools"},
        "scripts":{"prepack":command,"prepare":command,"postpack":command}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir(root.join("tools")).unwrap();
    let bin = root.join("tools/demo");
    fs::write(&bin, "").unwrap();
    fs::set_permissions(bin, fs::Permissions::from_mode(0o600)).unwrap();

    let package = Package::load(root).unwrap();
    let archive = package.archive(&options(root), &[]).unwrap();
    for event in ["prepack", "prepare", "postpack"] {
        let contents = fs::read_to_string(root.join(event)).unwrap();
        assert_eq!(contents.trim(), "tools/demo");
    }
    assert!(archive.manifest.get("bin").is_none());
    let inspected = modpkg_libnpmpack::inspect(&archive.data).unwrap();
    let files = inspected["files"].as_array().unwrap();
    let path = "tools/demo";
    let entry = files.iter().find(|file| file["path"] == path).unwrap();
    assert_eq!(entry["mode"], 0o600);
}

// npm/cli 7acc3775 pacote/lib/dir.js prepareDir: package-json binDir
// only falls back to directories.bin when the original bin is falsy.
#[cfg(unix)]
#[test]
fn prepare_uses_the_original_bin_to_choose_directory_expansion() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("tools")).unwrap();
    fs::write(root.join("tools/demo"), "").unwrap();
    for (bin, expected) in [
        (json!({}), "none"),
        (json!([]), "none"),
        (json!({"demo":5}), "none"),
        (json!(false), "tools/demo"),
        (json!(0), "tools/demo"),
        (json!(""), "tools/demo"),
    ] {
        let pkg = json!({
            "name":"demo", "version":"1.0.0", "directories":{"bin":"tools"},
            "bin":bin, "scripts":{"prepare":"echo ${npm_package_bin_demo:-none} >seen"}
        });
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        Package::load(root).unwrap().pack(&options(root)).unwrap();
        let seen = fs::read_to_string(root.join("seen")).unwrap();
        assert_eq!(seen.trim(), expected, "{bin}");
    }
}

// npm/cli 7acc3775 libnpmpack and pacote/lib/dir.js use distinct
// manifests. @npmcli/run-script/lib/run-script-pkg.js logs pkg._id.
#[test]
fn prepare_notices_use_the_reloaded_package_id() {
    use modpkg_libnpmpack::PackReporter;
    use std::cell::RefCell;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pre = if cfg!(windows) {
        "copy /Y after.json package.json"
    } else {
        "cp after.json package.json"
    };
    manifest(root, json!({"prepack":pre, "postpack":"echo done"}));
    let after = json!({
        "name":"changed", "version":"2.0.0", "_id":"stale",
        "scripts":{"prepare":"echo ready"}
    });
    fs::write(root.join("after.json"), after.to_string()).unwrap();

    let package = Package::load(root).unwrap();
    let source = Source::Directory(package);
    let messages = RefCell::new(Vec::new());
    let notice = |line: &str| messages.borrow_mut().push(line.to_owned());
    let reporter = PackReporter {
        script_notice: Some(&notice),
        ..PackReporter::default()
    };
    let mut opts = options(root);
    opts.foreground = true;
    source.pack_with_reporter(&opts, &[], reporter).unwrap();
    assert_eq!(
        messages.into_inner(),
        [
            "my-cool-pkg@1.0.0 prepack",
            pre,
            "changed@2.0.0 prepare",
            "echo ready",
            "my-cool-pkg@1.0.0 postpack",
            "echo done",
        ]
    );
}

// npm/cli 7acc3775 pacote/lib/dir.js #prepareDir and #tarOptions share
// this.package even when the prepare script updates the on-disk manifest.
#[cfg(unix)]
#[test]
fn prepare_edits_the_payload_but_not_the_tar_bin_filter() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut pkg = json!({
        "name": "demo", "version": "1.0.0", "bin": "old.js",
        "scripts": {"prepare": "cp after.json package.json"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    pkg["bin"] = json!("new.js");
    fs::write(root.join("after.json"), pkg.to_string()).unwrap();
    for name in ["old.js", "new.js"] {
        let path = root.join(name);
        fs::write(&path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    let package = Package::load(root).unwrap();
    let archive = package.archive(&options(root), &[]).unwrap();
    assert_eq!(archive.manifest["bin"], "new.js");
    let inspected = modpkg_libnpmpack::inspect(&archive.data).unwrap();
    let files = inspected["files"].as_array().unwrap();
    for (name, mode) in [("old.js", 0o711), ("new.js", 0o600)] {
        let file = files.iter().find(|file| file["path"] == name).unwrap();
        assert_eq!(file["mode"], mode, "{name}");
    }
}

// npm/cli 7acc3775 pacote/lib/dir.js manifest() calls package-json
// normalize before running prepare, including when ignoreScripts is set.
#[test]
fn directory_bins_are_validated_even_when_scripts_are_disabled() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut opts = options(root);
    opts.ignore_scripts = true;
    fs::write(root.join("run.js"), "").unwrap();
    for dir in [json!(true), json!(1), json!([]), json!({})] {
        let mut pkg = json!({
            "name":"demo", "version":"1.0.0", "directories":{"bin":dir}
        });
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        let err = Package::load(root).unwrap().pack(&opts).unwrap_err();
        assert_eq!(err.to_string(), "ref.replace is not a function");

        pkg["bin"] = json!({"demo":"run.js"});
        fs::write(root.join("package.json"), pkg.to_string()).unwrap();
        Package::load(root).unwrap().pack(&opts).unwrap();
    }
}

// npm/cli 7acc3775 pacote/lib/dir.js and @npmcli/package-json/lib/normalize.js.
// Only the surviving executable name is a required file for npm-packlist.
#[test]
fn bin_name_collisions_do_not_pack_superseded_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name": "demo", "version": "1.0.0", "files": [],
        "bin": {"a/run": "old.js", "b/run": "new.js"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for name in ["old.js", "new.js"] {
        fs::write(root.join(name), "").unwrap();
    }
    let package = Package::load(root).unwrap();
    let archive = package.archive(&options(root), &[]).unwrap();
    assert_eq!(archive.manifest, pkg);
    let files = archive.contents["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    let bin = files.iter().find(|file| file["path"] == "new.js").unwrap();
    assert_eq!(bin["mode"].as_u64().unwrap() & 0o111, 0o111);
}

// npm/cli 7acc3775 pacote/lib/dir.js #tarOptions rewrites only a
// patched package's tar entry, preserving indentation and line endings.
#[test]
fn stripped_package_uses_json_stringify_without_rewriting_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("package.json");
    let first = "{\r\n\t\"name\": \"demo\",\r\n\t\"version\": \"1.0.0\",\r\n";
    let raw = "\t\"count\": 9007199254740993,\r\n\t\"fraction\": 1e-6";
    let js = "\t\"count\": 9007199254740992,\r\n\t\"fraction\": 0.000001";
    for strip in [false, true] {
        let patch = if strip {
            ",\r\n\t\"patchedDependencies\": {}"
        } else {
            ""
        };
        let source = format!("{first}{raw}{patch}\r\n}}\r\n");
        fs::write(&manifest, &source).unwrap();
        let package = Package::load(root).unwrap();
        let archive = package.archive(&options(root), &[]).unwrap();
        let packed = archive.packed_text("package.json").unwrap().unwrap();
        let fields = if strip { js } else { raw };
        assert_eq!(packed, format!("{first}{fields}\r\n}}\r\n"));
        assert_eq!(fs::read_to_string(&manifest).unwrap(), source);
    }
}

// npm/cli 7acc3775 workspaces/libnpmpack/lib/index.js calls
// pacote.manifest before packing. Gzip failures keep their zlib codes.
#[test]
fn local_pack_distinguishes_bad_checksums_from_short_trailers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    manifest(root, json!({}));
    let opts = options(root);
    let package = Package::load(root).unwrap();
    let mut bytes = package.archive(&opts, &[]).unwrap().data;
    let cfg = config(root, &[("allow-file", "all")]);
    let path = root.join("sample.tgz");
    let spec = "./sample.tgz";
    let end = bytes.len();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(local(spec, root, &cfg, &opts).unwrap()["entryCount"], 1);
    for (offset, reason) in [(8, "incorrect data check"), (4, "incorrect length check")] {
        bytes[end - offset] ^= 1;
        fs::write(&path, &bytes).unwrap();
        let err = local(spec, root, &cfg, &opts).unwrap_err();
        assert_eq!(err, format!("Z_DATA_ERROR: {reason}"));
        bytes[end - offset] ^= 1;
    }
    bytes[2] ^= 1;
    fs::write(&path, &bytes).unwrap();
    let err = local(spec, root, &cfg, &opts).unwrap_err();
    assert_eq!(err, "Z_DATA_ERROR: unknown compression method");
    bytes[2] ^= 1;
    bytes.extend_from_slice(b"junk");
    fs::write(&path, &bytes).unwrap();
    let err = local(spec, root, &cfg, &opts).unwrap_err();
    assert_eq!(err, "Z_DATA_ERROR: incorrect header check");
    fs::write(&path, &bytes[..end - 1]).unwrap();
    let err = local(spec, root, &cfg, &opts).unwrap_err();
    assert!(err.starts_with("Z_BUF_ERROR:"), "{err}");
    fs::write(&path, b"not an archive").unwrap();
    let err = local(spec, root, &cfg, &opts).unwrap_err();
    assert!(err.starts_with("ETAR:"), "{err}");
}

#[test]
fn flattened_filename() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = root.join("src");
    let dest = root.join("dest");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dest).unwrap();
    let mut opts = options(&dest);
    opts.dry_run = false;
    let cfg = config(root, &[]);
    for name in [
        "x/../../../../../../escaped",
        r"x\..\..\..\..\..\..\escaped",
    ] {
        fs::write(
            src.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
        assert!(
            Package::load(&src).is_err(),
            "publication must reject invalid names"
        );
        local("file:./src", root, &cfg, &opts).unwrap();
        let files: Vec<_> = fs::read_dir(&dest)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(files, ["x-..-..-..-..-..-..-escaped-1.0.0.tgz"]);
        assert!(!root.join("escaped-1.0.0.tgz").exists());
    }
}

#[test]
fn write_between_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = "my-cool-pkg-1.0.0.tgz";
    let (pre, post) = if cfg!(windows) {
        (
            "if not exist my-cool-pkg-1.0.0.tgz (echo pre>prepack)",
            "if exist my-cool-pkg-1.0.0.tgz (echo post>postpack)",
        )
    } else {
        (
            "test ! -f my-cool-pkg-1.0.0.tgz && echo pre >prepack",
            "test -s my-cool-pkg-1.0.0.tgz && echo post >postpack",
        )
    };
    manifest(root, json!({"prepack":pre,"postpack":post}));
    let mut opts = options(root);
    opts.dry_run = false;
    let result = local("file:.", root, &config(root, &[]), &opts).unwrap();
    let bytes = fs::read(root.join(file)).unwrap();
    assert_eq!(
        modpkg_ssri::from_data(&bytes, "sha512")
            .unwrap()
            .to_string(),
        result["integrity"]
    );
    assert!(root.join("prepack").is_file() && root.join("postpack").is_file());
    let files = result["files"].as_array().unwrap();
    assert!(files.iter().any(|entry| entry["path"] == "prepack"));
    assert!(!files.iter().any(|entry| entry["path"] == "postpack"));
}

#[test]
fn foreground_and_ignore_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"prepack":"echo prepack > prepack"}));
    let mut opts = options(root);
    opts.foreground = true;
    let cfg = config(root, &[]);
    for ignore in [true, false] {
        opts.ignore_scripts = ignore;
        local("file:.", root, &cfg, &opts).unwrap();
        assert_eq!(root.join("prepack").is_file(), !ignore);
    }
}

#[test]
fn registry_spec() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({}));
    let mut opts = options(root);
    let archive = Package::load(root).unwrap().archive(&opts, &[]).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}/", server.local_addr().unwrap());
    let cfg = config(
        root,
        &[
            ("registry", &registry),
            ("fetch-retries", "0"),
            ("fetch-timeout", "4000"),
        ],
    );
    let tar_path = "/my-cool-pkg/-/my-cool-pkg-1.0.0.tgz";
    let data=json!({"name":"my-cool-pkg","dist-tags":{"latest":"1.0.0"},"versions":{"1.0.0":{"name":"my-cool-pkg","version":"1.0.0","dist":{"tarball":format!("{}{tar_path}",registry.trim_end_matches('/')),"integrity":archive.contents["integrity"]}}}}).to_string();
    let bytes = archive.data.clone();
    let worker = std::thread::spawn(move || {
        for (path, body) in [("/my-cool-pkg", data.as_bytes()), (tar_path, &bytes[..])] {
            let (socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut conn = BufReader::new(socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert_ne!(conn.read_line(&mut headers).unwrap(), 0);
            }
            assert!(headers.starts_with(&format!("GET {path} ")));
            write!(
                conn.get_mut(),
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            conn.get_mut().write_all(body).unwrap();
        }
    });
    let source = Source::load("my-cool-pkg", root, &cfg, |cfg, name, url, sri| {
        let bytes = modpkg_pacote::remote::registry_tarball(cfg, cfg.registry_for(name), url, sri)?;
        Ok((url.to_owned(), bytes))
    })
    .unwrap();
    opts.dry_run = false;
    let result = source.pack(&opts, &[]).unwrap();
    worker.join().unwrap();
    assert_eq!(result["integrity"], archive.contents["integrity"]);
    assert_eq!(
        fs::read(root.join("my-cool-pkg-1.0.0.tgz")).unwrap(),
        archive.data
    );
}

fn fixture_git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("empty"))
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

fn check_git_pack(spec: &str, contents: &Value, expected: &[&str]) {
    let mut paths: Vec<_> = contents["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap())
        .collect();
    paths.sort_unstable();
    assert_eq!(paths, expected);
    let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut npm = Command::new("node");
    npm.current_dir(root).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "PATHEXT",
        "COMSPEC",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            npm.env(key, value);
        }
    }
    let result = npm
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("empty"))
        .env("GIT_ALLOW_PROTOCOL", "file")
        .arg(fs::canonicalize(oracle).unwrap())
        .args([
            "pack",
            "--offline",
            "--allow-git=all",
            "--ignore-scripts",
            "--dry-run",
            "--json",
            "--cache",
        ])
        .arg(root.join("cache"))
        .arg(spec)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let reports: serde_json::Map<String, Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reports.len(), 1);
    for key in ["id", "filename", "entryCount", "unpackedSize", "files"] {
        assert_eq!(
            contents[key],
            reports[contents["name"].as_str().unwrap()][key],
            "{spec} {key}"
        );
    }
}

#[test]
fn git_spec() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let git = |args: &[&str]| fixture_git(root, args);
    git(&["init", "--quiet", "--template="]);
    manifest(root, json!({"postpack":"exit 93"}));
    fs::write(root.join(".npmrc"), "audit=false").unwrap();
    git(&["add", "-f", "--", "package.json", ".npmrc"]);
    git(&["commit", "-m", "fixture"]);
    let sha = git(&["rev-parse", "HEAD"]);
    let path = root
        .to_str()
        .unwrap()
        .replace('\\', "/")
        .replace(' ', "%20");
    let spec = format!("git+file:///{}#{sha}", path.trim_start_matches('/'));
    let opts = options(root);
    assert!(
        local(&spec, root, &config(root, &[("offline", "true")]), &opts)
            .unwrap_err()
            .starts_with("EALLOWGIT")
    );
    let cfg = config(root, &[("allow-git", "all"), ("offline", "true")]);
    let result = local(&spec, root, &cfg, &opts).unwrap();
    assert_eq!(result["filename"], "my-cool-pkg-1.0.0.tgz");
    assert_eq!(result["entryCount"], 1);

    check_git_pack(&spec, &result, &["package.json"]);

    // Selection must see both root rules and a nested gitignore fallback.
    // Check the immutable commit even if the worktree later changes.
    manifest(root, json!({"prepare":"exit 92","postpack":"exit 93"}));
    fs::create_dir(root.join("src")).unwrap();
    for (name, content) in [
        (".gitignore", "keep.js"),
        (".npmignore", "drop.js"),
        ("keep.js", "committed"),
        ("drop.js", "excluded"),
        ("src/.gitignore", "skip.js"),
        ("src/skip.js", "excluded"),
        ("src/keep.js", "nested"),
    ] {
        fs::write(root.join(name), content).unwrap();
    }
    git(&["add", "-f", "--", "."]);
    git(&["commit", "-m", "selection"]);
    let selected = git(&["rev-parse", "HEAD"]);
    let next = format!("git+file:///{}#{selected}", path.trim_start_matches('/'));
    assert!(
        local(&next, root, &cfg, &opts)
            .unwrap_err()
            .contains("ENOTSUP")
    );
    let mut direct = options(root);
    direct.ignore_scripts = true;
    let reference = Package::load(root).unwrap().archive(&direct, &[]).unwrap();
    fs::write(root.join("keep.js"), "uncommitted").unwrap();
    let cfg = config(
        root,
        &[
            ("allow-git", "all"),
            ("offline", "true"),
            ("ignore-scripts", "true"),
        ],
    );
    let source = Source::load(&next, root, &cfg, |_, _, _, _| panic!("registry")).unwrap();
    let Source::Tarball {
        bytes, contents, ..
    } = source
    else {
        panic!("expected packed Git data");
    };
    assert_eq!(contents, reference.contents);
    assert_eq!(bytes, reference.data);
    check_git_pack(
        &next,
        &contents,
        &["keep.js", "package.json", "src/keep.js"],
    );
}

#[test]
fn git_spec_files_and_nested_ignores() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fixture_git(root, &["init", "--quiet", "--template="]);
    fs::create_dir(root.join("src")).unwrap();
    let pkg = json!({
        "name": "@scope/git-tools", "version": "1.2.3", "files": ["src"],
        "scripts": {"postpack":"exit 93"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    for (name, data) in [
        ("README.md", "always included"),
        (".npmignore", "src/"),
        ("src/.gitignore", "included.js"),
        ("src/.npmignore", "excluded.js"),
        ("src/included.js", "keep"),
        ("src/excluded.js", "drop"),
        ("unlisted.js", "drop"),
    ] {
        fs::write(root.join(name), data).unwrap();
    }
    fixture_git(root, &["add", "-f", "--", "."]);
    fixture_git(root, &["commit", "-m", "nested rules"]);
    let sha = fixture_git(root, &["rev-parse", "HEAD"]);
    let path = root
        .to_str()
        .unwrap()
        .replace('\\', "/")
        .replace(' ', "%20");
    let spec = format!("git+file:///{}#{sha}", path.trim_start_matches('/'));
    let cfg = config(root, &[("allow-git", "all"), ("offline", "true")]);
    let contents = local(&spec, root, &cfg, &options(root)).unwrap();
    check_git_pack(
        &spec,
        &contents,
        &["README.md", "package.json", "src/included.js"],
    );
}
