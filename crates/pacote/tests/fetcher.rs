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
