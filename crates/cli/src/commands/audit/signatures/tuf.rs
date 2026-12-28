//! Sigstore's public TUF repository supplies authenticated registry keys.
//! This adapter does not verify provenance or other attestation bundles.
use super::key_source::TrustProvider;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::OnceLock,
};
use tokio::runtime::{Builder, Runtime};
use tough::{
    DefaultTransport, ExpirationEnforcement, IntoVec, Repository, RepositoryLoader, TargetName,
    Transport, TransportError, TransportStream,
};
use url::Url;

const MIRROR: &str = "https://tuf-repo-cdn.sigstore.dev/";
const ROOT: &[u8] = include_bytes!("sigstore/root.json");
const REFRESH: &str = "ETUF: error refreshing TUF metadata";
const TARGET: &str = "ETUF: error retrieving authenticated registry keys";

// tough 0.24.1 prefixes the full target path with its digest. Sigstore
// and npm's tuf-js put it on the basename inside each registry directory.
// Only adapt the request path. tough still verifies length and digest.
fn target_url(mut url: Url) -> Url {
    if url.as_str().starts_with(MIRROR)
        && let Some(path) = url.path().strip_prefix("/targets/")
        && let Some((digest, nested)) = path.split_once('.')
        && digest.len() == 64
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
        && let Some((directory, file)) = nested.rsplit_once('/')
        && file == "keys.json"
        && !directory.is_empty()
    {
        let path = format!("/targets/{directory}/{digest}.{file}");
        url.set_path(&path);
    }
    url
}

#[derive(Clone, Debug, Default)]
struct SigstoreTransport(DefaultTransport);

#[tough::async_trait]
impl Transport for SigstoreTransport {
    async fn fetch(&self, url: Url) -> Result<TransportStream, TransportError> {
        self.0.fetch(target_url(url)).await
    }
}

pub(super) struct Provider {
    offline: bool,
    session: OnceLock<Result<Session, String>>,
}

impl Provider {
    pub(super) fn new(offline: bool) -> Self {
        Self {
            offline,
            session: OnceLock::new(),
        }
    }
}

impl TrustProvider for Provider {
    fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        if self.offline {
            return Err("ENOTCACHED: cannot refresh Sigstore TUF metadata offline".into());
        }
        match self.session.get_or_init(Session::open) {
            Ok(session) => session.target(name),
            Err(error) => Err(error.clone()),
        }
    }
}

struct Session {
    runtime: Runtime,
    repo: Repository,
    _lock: File,
}

impl Session {
    fn open() -> Result<Self, String> {
        // Do not allow a project .npmrc to select trust anchors, mirrors or
        // the directory containing the trusted client's rollback state.
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = std::env::var_os(home)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .ok_or("ETUF: expected an absolute home directory")?;
        let cache = home.join(".modpkg").join("sigstore-tuf");
        let mirror = Url::parse(MIRROR).map_err(|_| REFRESH)?;
        let targets = mirror.join("targets/").map_err(|_| REFRESH)?;
        Self::load(ROOT, mirror, targets, &cache)
    }

    fn load(root: &[u8], metadata: Url, targets: Url, cache: &Path) -> Result<Self, String> {
        let storage = "ETUF: cannot open the Sigstore metadata store";
        fs::create_dir_all(cache).map_err(|_| storage)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(cache.join("client.lock"))
            .map_err(|_| storage)?;
        lock.try_lock().map_err(|_| "ETUF: metadata store busy")?;
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| REFRESH)?;
        let loader = RepositoryLoader::new(&root, metadata, targets)
            .transport(SigstoreTransport::default())
            .datastore(cache)
            .expiration_enforcement(ExpirationEnforcement::Safe);
        let repo = runtime.block_on(loader.load()).map_err(|_| REFRESH)?;
        Ok(Self {
            runtime,
            repo,
            _lock: lock,
        })
    }

    fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let target = TargetName::new(name).map_err(|_| TARGET)?;
        if target.resolved() != name {
            return Err(TARGET.into());
        }
        self.runtime.block_on(async {
            let stream = self.repo.read_target(&target).await.map_err(|_| TARGET)?;
            let Some(stream) = stream else {
                return Ok(None);
            };
            // Verification completes only at EOF. Do not parse partial bytes.
            let data = stream.into_vec().await.map_err(|_| TARGET)?;
            Ok(Some(data))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistent_snapshot_hash_applies_to_the_registry_key_basename_only() {
        let digest = "a".repeat(64);
        for directory in ["registry.npmjs.org", "registry.example:8443/team"] {
            let raw = format!("{MIRROR}targets/{digest}.{directory}/keys.json");
            let expected = format!("{MIRROR}targets/{directory}/{digest}.keys.json");
            assert_eq!(target_url(Url::parse(&raw).unwrap()).as_str(), expected);
        }
        for relative in [
            "16.root.json",
            "timestamp.json",
            "targets/registry.npmjs.org/keys.json",
        ] {
            let url = Url::parse(MIRROR).unwrap().join(relative).unwrap();
            assert_eq!(target_url(url.clone()), url);
        }
    }

    #[test]
    fn pinned_sigstore_bootstrap_has_the_expected_signed_root() {
        let root: tough::schema::Signed<tough::schema::Root> =
            serde_json::from_slice(ROOT).unwrap();
        assert_eq!(root.signed.version.get(), 15);
        root.signed.verify_role(&root).unwrap();
    }

    #[test]
    fn offline_refuses_refresh_before_opening_the_metadata_store() {
        let provider = Provider::new(true);
        let error = provider.target("registry.npmjs.org/keys.json").unwrap_err();
        assert!(error.starts_with("ENOTCACHED"));
        assert!(provider.session.get().is_none());
    }

    #[test]
    fn missing_signed_metadata_never_selects_the_registry_fallback() {
        let data = tempfile::tempdir().unwrap();
        let metadata = Url::from_directory_path(data.path()).unwrap();
        let root = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tuf/metadata/1.root.json"
        ));
        let cache = data.path().join("cache");
        let session = Session::load(root, metadata.clone(), metadata, &cache);
        let provider = Provider::new(false);
        assert!(provider.session.set(session).is_ok());
        let error = super::super::key_source::signing_keys(
            "https://registry.example/",
            Some(&provider),
            || panic!("unexpected registry fallback"),
            |_| panic!("unexpected fallback warning"),
        )
        .unwrap_err();
        assert_eq!(error, REFRESH);
    }

    #[test]
    fn signed_reference_repository_distinguishes_absent_and_unreadable_targets() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tuf");
        let data = tempfile::tempdir().unwrap();
        let targets = data.path().join("targets");
        fs::create_dir(&targets).unwrap();
        let file = targets.join("file1.txt");
        let original = fs::read(fixture.join("targets/file1.txt")).unwrap();
        fs::write(&file, &original).unwrap();
        let metadata = fixture.join("metadata");
        let root = fs::read(metadata.join("1.root.json")).unwrap();
        let metadata = Url::from_directory_path(metadata).unwrap();
        let targets = Url::from_directory_path(targets).unwrap();
        let cache = data.path().join("cache");
        let session = Session::load(&root, metadata, targets, &cache).unwrap();
        let provider = Provider::new(false);
        assert!(provider.session.set(Ok(session)).is_ok());
        assert!(
            provider
                .attestations(&serde_json::Value::Null, false)
                .is_err()
        );
        assert_eq!(provider.target("absent.json").unwrap(), None);
        // Only authenticated absence may select registry keys.
        let registry = "https://registry.example/";
        let mut warnings = Vec::new();
        let fallback = super::super::key_source::signing_keys(
            registry,
            Some(&provider),
            || Ok(Vec::new()),
            |message| warnings.push(message.to_string()),
        )
        .unwrap();
        assert!(fallback.is_empty());
        assert_eq!(
            warnings,
            [format!(
                "Fetching verification keys using TUF failed.  Fetching directly from {registry}."
            )]
        );
        let key = "file1.txt";
        assert_eq!(provider.target(key).unwrap().as_ref(), Some(&original));
        // The same size alone is insufficient. Require full stream verification.
        fs::write(&file, vec![0; original.len()]).unwrap();
        assert_eq!(provider.target(key).unwrap_err(), TARGET);
        fs::remove_file(file).unwrap();
        assert_eq!(provider.target(key).unwrap_err(), TARGET);
    }
}
