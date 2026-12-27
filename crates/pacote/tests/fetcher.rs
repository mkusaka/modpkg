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
