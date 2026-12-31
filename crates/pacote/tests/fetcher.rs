//! npm/pacote test/fetcher.js.
use modpkg_npm_package_arg::npa;
use modpkg_pacote::fetcher::Fetcher;
use std::path::Path;

#[test]
fn get() {
    for (raw, kind) in [
        ("foo", "RegistryFetcher"),
        ("foo@bar", "RegistryFetcher"),
        ("foo@1.2", "RegistryFetcher"),
        ("foo@1.2.3", "RegistryFetcher"),
        ("npm:foo@2", "RegistryFetcher"),
        ("@foo/bar", "RegistryFetcher"),
        ("@foo/bar@1.2", "RegistryFetcher"),
        ("@foo/bar@1.2.3", "RegistryFetcher"),
        ("foo.tgz", "FileFetcher"),
        ("/path/to/foo", "DirFetcher"),
        ("npm/foo", "GitFetcher"),
        ("git+https://github.com/npm/foo", "GitFetcher"),
        ("https://server.com/foo.tgz", "RemoteFetcher"),
    ] {
        let spec = npa(raw, Path::new(".")).unwrap();
        let actual = match Fetcher::get(&spec) {
            Fetcher::Registry(target) => {
                if raw == "npm:foo@2" {
                    assert_eq!(target.name.as_deref(), Some("foo"));
                    assert_eq!(target.raw_spec, "2");
                }
                "RegistryFetcher"
            }
            Fetcher::File(_) => "FileFetcher",
            Fetcher::Directory(_) => "DirFetcher",
            Fetcher::Remote(_) => "RemoteFetcher",
            Fetcher::Git(_) => "GitFetcher",
        };
        assert_eq!(actual, kind, "{raw}");
    }
}

#[test]
fn installation_arguments() {
    use modpkg_pacote::fetcher::{InstallConfig, InstallOptions};

    // npm/pacote v22.0.1 test/fetcher.js "snapshot the npmInstallCmd
    // and npmInstallConfig" uses dirname(cache), and omits falsy before.
    let root = std::path::MAIN_SEPARATOR_STR;
    for (path, parent) in [(root, root), ("cache", "."), ("base/_cacache", "base")] {
        let options = InstallOptions {
            before: Some(""),
            ..Default::default()
        };
        let config = InstallConfig::new(Path::new(path), options);
        assert_eq!(config.npm_cli_config[0], format!("--cache={parent}"));
        let args = &config.npm_cli_config;
        assert!(!args.iter().any(|s| s.starts_with("--before=")));
    }

    let cutoff = "1979-07-01T19:10:00.000Z";
    for before in [None, Some(cutoff)] {
        let config = InstallConfig::new(
            Path::new(""),
            InstallOptions {
                before,
                ..Default::default()
            },
        );
        assert_eq!(config.npm_bin, "npm");
        assert_eq!(config.npm_install_cmd, ["install", "--force"]);
        assert!(config.cache.ends_with("_cacache"));
        let parent = config.cache.parent().unwrap();
        assert!(!parent.ends_with("_cacache"));
        let cache = format!("--cache={}", parent.display());
        let mut expected = vec![
            cache.as_str(),
            "--prefer-offline=false",
            "--prefer-online=false",
            "--offline=false",
            "--no-progress",
            "--no-save",
            "--no-audit",
            "--include=dev",
            "--include=peer",
            "--include=optional",
            "--no-package-lock-only",
            "--no-dry-run",
            "--global=false",
        ];
        if before.is_some() {
            expected.insert(4, "--before=1979-07-01T19:10:00.000Z");
        }
        assert_eq!(config.npm_cli_config, expected);
    }
    let custom = InstallConfig::new(
        Path::new(""),
        InstallOptions {
            npm_bin: Some("yarn"),
            npm_install_cmd: Some(&["install", "blerg"]),
            npm_cli_config: Some(&["--some", "--yarn", "--stuff"]),
            ..Default::default()
        },
    );
    assert_eq!(custom.npm_bin, "yarn");
    assert_eq!(custom.npm_install_cmd, ["install", "blerg"]);
    assert_eq!(custom.npm_cli_config, ["--some", "--yarn", "--stuff"]);
}

// test/fetcher.js:551. Selection alone does not initiate a fetch.
#[test]
fn allow_sources() {
    use modpkg_config::Config;
    use std::collections::BTreeMap;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let env = BTreeMap::from([
        ("HOME".into(), root.display().to_string()),
        ("PREFIX".into(), root.display().to_string()),
    ]);
    for (key, spec, code) in [
        ("allow-git", "npm/foo", "EALLOWGIT"),
        ("allow-remote", "http://npmjs.org/package", "EALLOWREMOTE"),
        ("allow-file", "./local.tgz", "EALLOWFILE"),
        ("allow-directory", "./local/dir", "EALLOWDIRECTORY"),
        ("allow-registry", "@npmcli/test", "EALLOWREGISTRY"),
        ("allow-registry", "@npmcli/test@1.0.0", "EALLOWREGISTRY"),
        ("allow-registry", "@npmcli/test@latest", "EALLOWREGISTRY"),
        (
            "allow-registry",
            "myalias@npm:@npmcli/test@1.2.3",
            "EALLOWREGISTRY",
        ),
    ] {
        let input = npa(spec, root).unwrap();
        for (policy, is_root, expected) in [
            (None, None, None),
            (Some("all"), None, None),
            (Some("root"), Some(true), None),
            (Some("none"), None, Some(code)),
            (Some("none"), Some(true), Some(code)),
            (Some("root"), None, Some(code)),
            (Some("root"), Some(false), Some(code)),
        ] {
            let mut cli = BTreeMap::new();
            if let Some(value) = policy {
                cli.insert(key.to_owned(), value.to_owned());
            }
            let cfg = Config::load_from(root, &env, &cli, None).unwrap();
            let result = Fetcher::get_with_policy(&input, &cfg, is_root);
            assert_eq!(result.err(), expected, "{spec} {policy:?} {is_root:?}");
        }
    }
}

// Only the three nested check() registrations at line 180. The outer
// stream-specific warning and retry tests are separate upstream checks.
#[test]
fn extract_file_cache_states() {
    use modpkg_pacote::file::{FileFetcher, FileOptions};
    use modpkg_ssri::Integrity;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("abbrev-1.1.1.tgz");
    let bytes = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    fs::write(&file, bytes).unwrap();
    let resolved = file.canonicalize().unwrap();
    let cache = root.join("cache");
    let sri = "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==";
    let digest = Integrity::parse(sri).unwrap();
    for state in ["uncached", "cached", "badcache"] {
        if state == "cached" {
            // A cache hit must not read from the source file again.
            fs::write(&file, "unexpected source read").unwrap();
        } else if state == "badcache" {
            fs::write(&file, bytes).unwrap();
            let hex = digest.preferred().hex_digest();
            let path = cache
                .join("content-v2/sha512")
                .join(&hex[..2])
                .join(&hex[2..4])
                .join(&hex[4..]);
            let mut corrupt = bytes.to_vec();
            corrupt.extend_from_slice(b"wrong content, not a tarball");
            fs::write(path, corrupt).unwrap();
        }
        let options = FileOptions {
            integrity: (state != "uncached").then_some(sri),
            ..Default::default()
        };
        let source =
            FileFetcher::open_with_options(root, "file:abbrev-1.1.1.tgz", &cache, &options)
                .unwrap();
        let target = root.join(state);
        fs::create_dir(&target).unwrap();
        let result = source.extract(&target).unwrap();
        assert_eq!(result["resolved"], resolved.to_str().unwrap());
        assert_eq!(result["integrity"], sri);
        let package: serde_json::Value =
            serde_json::from_slice(&fs::read(target.join("package.json")).unwrap()).unwrap();
        assert_eq!(package["name"], "abbrev");
        assert_eq!(package["version"], "1.1.1");
        assert_eq!(
            modpkg_cacache::read(&cache, &digest).unwrap().as_slice(),
            bytes
        );
    }
}

// npm/pacote test/fetcher.js:175. The native fetcher validates the
// complete stream at open time before allowing any extraction.
fn extract_archive(root: &Path, spec: &str, integrity: Option<&str>) -> Result<(), String> {
    use modpkg_pacote::file::{FileFetcher, FileOptions};
    let options = FileOptions {
        integrity,
        ..Default::default()
    };
    let archive = FileFetcher::open_with_options(root, spec, &root.join("cache"), &options)?;
    archive
        .extract(&root.join("dest"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn non_retriable_cache_error() {
    use modpkg_ssri::Integrity;
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache");
    let bytes = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    fs::write(root.join("abbrev.tgz"), bytes).unwrap();
    let sri = modpkg_ssri::from_data(bytes, "sha512").unwrap().to_string();
    let key = Integrity::parse(&sri).unwrap();
    let hex = key.preferred().hex_digest();
    let path = cache
        .join("content-v2/sha512")
        .join(&hex[..2])
        .join(&hex[2..4])
        .join(&hex[4..]);
    // A directory in the digest slot reliably fails even as root. Preserve
    // the actual platform error rather than treating it as a cache miss.
    fs::create_dir_all(&path).unwrap();
    let expected = modpkg_cacache::read(&cache, &key).unwrap_err();
    assert!(!matches!(
        expected.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData
    ));
    let dest = root.join("dest");
    fs::create_dir(&dest).unwrap();
    let result = extract_archive(root, "file:abbrev.tgz", Some(&sri));
    assert_eq!(result.unwrap_err(), expected.to_string());
    assert!(path.is_dir());
    assert!(fs::read_dir(&dest).unwrap().next().is_none());

    fs::remove_dir(path).unwrap();
    extract_archive(root, "file:abbrev.tgz", Some(&sri)).unwrap();
    assert!(dest.join("package.json").is_file());
}

#[test]
fn non_retriable_missing_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "abbrev-1.1.1.tgz-not-here.tgz";
    let file = root.join(name);
    let missing = file.symlink_metadata().unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    assert!(missing.raw_os_error().is_some());
    let error = extract_archive(root, name, None).unwrap_err();
    let path = file.display();
    assert_eq!(
        error,
        format!("ENOENT: no such file or directory, open '{path}' ({missing})")
    );
    assert!(!root.join("cache").exists());
    assert!(!root.join("dest").exists());
}

#[test]
fn incorrect_extraction_integrity_never_publishes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    assert_eq!(bytes.len(), 2301);
    std::fs::write(root.join("abbrev.tgz"), bytes).unwrap();
    let mismatch = modpkg_ssri::from_data(b"other", "sha512")
        .unwrap()
        .to_string();
    for sri in ["sha512-0", &mismatch] {
        let error = extract_archive(root, "file:abbrev.tgz", Some(sri)).unwrap_err();
        assert!(error.starts_with("EINTEGRITY"), "{error}");
        assert!(!root.join("dest").exists());
    }
}

// npm/pacote test/fetcher.js:330. Keep the diagnostic payload separate
// from the public string error, including for an incomplete expected pin.
#[test]
fn checksum_failure_details() {
    use modpkg_pacote::file::{FileFetcher, FileOptions};
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = include_bytes!("fixtures/abbrev-1.1.1.tgz");
    let cache = root.join("cache");
    let name = "abbrev-1.1.1.tgz";
    std::fs::write(root.join(name), bytes).unwrap();
    let found = "sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==";
    let options = FileOptions {
        integrity: Some("sha512-0"),
        ..Default::default()
    };
    let Err(error) = FileFetcher::open_checked(root, name, &cache, &options) else {
        panic!("incomplete checksum accepted");
    };
    assert!(error.to_string().starts_with("EINTEGRITY"));
    let detail = error.checksum.unwrap();
    assert_eq!(detail.code, "EINTEGRITY");
    assert_eq!(detail.algorithm, "sha512");
    assert_eq!(detail.size, 2301);
    assert_eq!(
        detail.message,
        format!(
            "sha512-0 integrity checksum failed when using sha512: wanted sha512-0 but got {found}. (2301 bytes)"
        )
    );
    let expected = json!({
        "source":"sha512-0", "algorithm":"sha512", "digest":"0", "options":[]
    });
    assert_eq!(detail.sri, json!({"sha512": [expected]}));
    assert_eq!(detail.expected, [expected]);
    assert_eq!(detail.found["sha512"][0]["source"], found);
    assert!(!cache.exists());

    // A complete but incorrect pin must report the same bytes rejected
    // by the cache writer. Use a different algorithm and archive size.
    let data = b"different archive bytes";
    std::fs::write(root.join(name), data).unwrap();
    let wrong = modpkg_ssri::from_data(bytes, "sha256").unwrap().to_string();
    let options = FileOptions {
        integrity: Some(&wrong),
        ..Default::default()
    };
    let Err(error) = FileFetcher::open_checked(root, name, &cache, &options) else {
        panic!("mismatched checksum accepted");
    };
    let detail = error.checksum.unwrap();
    assert_eq!(detail.algorithm, "sha256");
    assert_eq!(detail.size, data.len());
    assert_eq!(detail.expected[0]["source"], wrong);
    assert_eq!(
        detail.found["sha256"][0]["source"],
        modpkg_ssri::from_data(data, "sha256").unwrap().to_string()
    );
    assert!(!cache.exists());
}
