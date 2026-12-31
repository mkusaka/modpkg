//! GitFetcher subset from pacote/lib/git.js. Only immutable commit archives
//! are accepted. Git sources have no registry SRI per npm RFC 525.
use flate2::{Compression, write::GzEncoder};
use modpkg_config::Config;
use modpkg_git::{archive_tree, revs, valid_sha, validate_remote};
use modpkg_npm_package_arg::{Kind, PackageSpec};
use modpkg_npm_pick_manifest::{Options, pick_manifest};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Error, Write},
    path::Path,
};

fn origin(spec: &PackageSpec) -> Result<String, String> {
    if spec.kind != Kind::Git || spec.git_subdir.is_some() {
        return Err("ENOTSUP: expected a git repository without subdirectory".into());
    }
    let raw = if let Some(host) = modpkg_hosted_git_info::from_url(&spec.raw_spec) {
        if host.auth.is_some() {
            return Err("EINVALIDGIT: credentials in repository URL".into());
        }
        host.render("https", true, true)
    } else {
        spec.fetch_spec
            .clone()
            .ok_or("EINVALIDGIT: missing repository URL")?
    };
    let url = validate_remote(&raw).map_err(|e| e.to_string())?;
    if url.scheme() == "file" && !spec.raw_spec.starts_with("git+file:///") {
        return Err("EINVALIDGIT: local repository requires an explicit file URL".into());
    }
    Ok(url.to_string())
}
fn pinned(resolved: &str) -> io::Result<(String, &str)> {
    let (repo, sha) = resolved
        .split_once('#')
        .filter(|(_, sha)| valid_sha(sha))
        .ok_or_else(|| Error::other("EGITCHECKOUT: expected a pinned git dependency"))?;
    let repo = modpkg_hosted_git_info::github_lock_remote(repo)
        .or_else(|| repo.strip_prefix("git+").map(str::to_owned))
        .ok_or_else(|| Error::other("EINVALIDGIT: expected a git URL"))?;
    if validate_remote(&repo)?.as_str() != repo {
        return Err(Error::other("EINVALIDGIT: non-canonical git URL"));
    }
    Ok((repo, sha))
}
pub fn matches_origin(spec: &PackageSpec, resolved: &str) -> bool {
    let Ok((repo, sha)) = pinned(resolved) else {
        return false;
    };
    origin(spec).is_ok_and(|expected| expected == repo)
        && spec
            .git_committish
            .as_deref()
            .filter(|s| valid_sha(s))
            .is_none_or(|pin| sha == pin)
}

pub fn resolve(c: &Config, spec: &PackageSpec) -> Result<String, String> {
    let remote = origin(spec)?;
    let committish = spec
        .git_committish
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    if valid_sha(committish) {
        return Ok(format!("git+{remote}#{committish}"));
    }
    let refs = revs(&remote, c.offline()).map_err(|e| e.to_string())?;
    // GitFetcher only consults release tags for a truthy gitRange.
    // An explicit empty #semver: still resolves the repository HEAD.
    let git_range = spec.git_range.as_deref().filter(|s| !s.is_empty());
    // Omitted first-parent counts mean one. Translate only these
    // equivalent spellings to the existing bounded numeric operation.
    let first_parent = match committish {
        "HEAD~" | "HEAD^" | "HEAD^1" => Some("1"),
        "HEAD^0" => Some("0"),
        _ => committish.strip_prefix("HEAD~"),
    };
    if git_range.is_none()
        && let Some(raw) = first_parent
    {
        let missing = "EGITPATHSPEC: no matching reference";
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(missing.into());
        }
        let offset = raw.parse::<u16>().map_err(|_| missing)?;
        let head = refs.refs.get("HEAD").ok_or(missing)?;
        let sha = modpkg_git::first_parent(&remote, &head.sha, offset, c.offline())
            .map_err(|e| e.to_string())?;
        return Ok(format!("git+{remote}#{sha}"));
    }
    let doc = if let Some(range) = git_range {
        let mut pack = json!({"name":spec.name,"versions":{},"dist-tags":{}});
        for v in refs.versions.keys() {
            pack["versions"][v] = json!({"version":v});
        }
        for (k, v) in &refs.dist_tags {
            pack["dist-tags"][k] = json!(v);
        }
        // GitFetcher passes the caller's defaultTag to pickManifest.
        // Git refs have no registry publication times or engine metadata.
        let options = Options {
            default_tag: c.get("tag").unwrap_or("latest").into(),
            ..Default::default()
        };
        let selected = pick_manifest(&pack, range, &options).map_err(|e| e.to_string())?;
        selected["version"]
            .as_str()
            .and_then(|v| refs.versions.get(v))
    } else {
        refs.refs.get(committish)
    }
    .ok_or("EGITPATHSPEC: no matching reference")?;
    Ok(format!("git+{remote}#{}", doc.sha))
}

mod preparation;
pub use preparation::{PreparationContext, preparation_context};

pub type Runner<'a> = dyn Fn(&Path, &Value) -> io::Result<()> + 'a;

#[derive(Clone, Copy)]
struct Preparation<'a> {
    hosted: Option<&'a [u8]>,
    run: Option<&'a Runner<'a>>,
    links: &'a [(&'a str, &'a str)],
    parent: Option<&'a Path>,
    list: &'a super::dir::Packlist<'a>,
}

/// An explicitly authorized provider archive, independently pinned by
/// the caller. The archive digest does not replace the Git revision.
pub struct HostedArchive<'a> {
    pub resolved: &'a str,
    pub data: &'a [u8],
    pub integrity: &'a str,
}

/// Hosted providers can hide a private archive behind an HTTP 404.
/// Keep that status distinct from arbitrary I/O or verification errors.
pub enum HostedResponse<'a> {
    Archive(HostedArchive<'a>),
    Http { resolved: &'a str, status: u16 },
}

impl<'a> HostedResponse<'a> {
    pub fn from_http_error(
        resolved: &'a str,
        error: &modpkg_npm_registry_fetch::errors::HttpError,
    ) -> Self {
        Self::Http {
            resolved,
            status: error.status.as_u16(),
        }
    }
}

type Packer<'a> = dyn FnMut(&Path) -> io::Result<Vec<u8>> + 'a;

enum Packing<'a> {
    Raw,
    Prepared(Preparation<'a>),
    Filtered(&'a mut Packer<'a>),
    ExplicitPack(&'a mut Packer<'a>),
}

// pacote GitFetcher starts an install for build/prepack keys, but install
// never runs those events and DirFetcher only runs prepare. Limit the
// shortcut to inert, dependency-free local packages for explicit pack.
fn no_install_work(repo: &str, root: &Path, pkg: &Value) -> io::Result<bool> {
    if !repo.starts_with("file:///")
        || !pkg["scripts"].as_object().is_some_and(|scripts| {
            !scripts.is_empty()
                && scripts.iter().all(|(name, command)| {
                    matches!(name.as_str(), "build" | "prepack") && command.is_string()
                })
        })
    {
        return Ok(false);
    }
    for field in [
        "workspaces",
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
        "bundleDependencies",
        "bundledDependencies",
        "overrides",
        "config",
        "devEngines",
        "engines",
        "os",
        "cpu",
        "libc",
        "gypfile",
        "allowScripts",
    ] {
        if !pkg[field].is_null() {
            return Ok(false);
        }
    }
    for path in [
        "binding.gyp",
        ".npmrc",
        "npm-shrinkwrap.json",
        "package-lock.json",
        "yarn.lock",
        "node_modules",
        ".gitmodules",
    ] {
        if root.join(path).try_exists()? {
            return Ok(false);
        }
    }
    Ok(true)
}

// pacote/lib/git.js reads both manifests through package-json, whose
// parser removes one initial BOM. Keep the raw fields for the existing
// preparation and identity checks, and never rewrite the archived bytes.
fn checkout_manifest(root: &Path) -> io::Result<Value> {
    let bytes = fs::read(root.join("package.json"))?;
    let source = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    Ok(serde_json::from_slice(source)?)
}

fn fetch(
    c: &Config,
    resolved: &str,
    subdir: Option<&str>,
    packing: Packing<'_>,
) -> io::Result<(Vec<u8>, Value)> {
    let (repo, sha) = pinned(resolved)?;
    let parent = match &packing {
        Packing::Prepared(plan) => plan.parent,
        _ => None,
    };
    let (dir, data) = if let Packing::Prepared(plan) = &packing
        && !plan.links.is_empty()
    {
        let options = modpkg_git::LocalCloneOptions {
            shallow: true,
            submodules: plan.links,
        };
        let temp = std::env::temp_dir();
        let dir = modpkg_git::clone_local(&repo, Some(sha), parent.unwrap_or(&temp), &options)?;
        // Only top-level gitlinks are supported. Remove repository internals
        // before any caller-supplied hook or packlist sees this checkout.
        fs::remove_dir_all(dir.path().join(".git"))?;
        for entry in fs::read_dir(dir.path())? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                let metadata = entry.path().join(".git");
                if metadata.try_exists()? {
                    fs::remove_dir_all(metadata)?;
                }
            }
        }
        (dir, Vec::new())
    } else {
        let dir = if let Some(parent) = parent {
            tempfile::Builder::new()
                .prefix("git-clone")
                .tempdir_in(parent)?
        } else {
            tempfile::tempdir()?
        };
        // Keep both ignore files until npm-packlist has selected the files.
        if let Packing::Prepared(Preparation {
            hosted: Some(data), ..
        }) = &packing
        {
            // Hosted providers pass gzip streams through RemoteFetcher.
            // Preserve the gzip-only contract and validate every member
            // before checkout preparation or selection by npm-packlist.
            let reader = super::ArchiveDecoder::new(*data)?;
            super::visit_archive(reader, dir.path(), super::ArchiveMode::HostedCheckout)?;
            (dir, Vec::new())
        } else {
            let data = archive_tree(&repo, sha, c.offline(), subdir)?;
            super::visit_archive(&data[..], dir.path(), super::ArchiveMode::Checkout)?;
            (dir, data)
        }
    };
    let mut pkg = checkout_manifest(dir.path())?;
    let invalid = || Error::other("EINVALIDPACKAGEDATA: git dependency requires name and version");
    let name = pkg["name"].as_str().ok_or_else(invalid)?;
    let version = pkg["version"].as_str().ok_or_else(invalid)?;
    if modpkg_npm_package_arg::resolve(Some(name), version, Path::new("."))
        .map_err(|_| invalid())?
        .kind
        != Kind::Version
    {
        return Err(invalid());
    }
    let requires_prepare = !pkg["workspaces"].is_null()
        || pkg["scripts"].as_object().is_some_and(|scripts| {
            [
                "prepare",
                "prepack",
                "preinstall",
                "install",
                "postinstall",
                "build",
            ]
            .iter()
            .any(|s| scripts.contains_key(*s))
        })
        || dir.path().join("binding.gyp").exists();
    if requires_prepare && c.get("ignore-scripts") != Some("true") {
        match &packing {
            Packing::Prepared(Preparation { run: Some(run), .. }) => {
                preparation::run(resolved, || run(dir.path(), &pkg))?;
            }
            Packing::ExplicitPack(_) if no_install_work(&repo, dir.path(), &pkg)? => {}
            _ => {
                return Err(Error::other(
                    "ENOTSUP: git source requires unsupported package preparation",
                ));
            }
        }
    }
    let bytes = match packing {
        Packing::Raw => {
            let mut writer = GzEncoder::new(Vec::new(), Compression::default());
            writer.write_all(&data)?;
            writer.finish()?
        }
        Packing::Filtered(pack) | Packing::ExplicitPack(pack) => pack(dir.path())?,
        Packing::Prepared(approved) => {
            let bytes = super::dir::DirFetcher::open(
                dir.path(),
                resolved,
                super::dir::Options {
                    packlist: Some(approved.list),
                    ignore_scripts: true,
                    ..Default::default()
                },
            )?
            .pack_bytes()?;
            let checked = tempfile::tempdir()?;
            super::extract(&bytes, checked.path())?;
            let prepared = checkout_manifest(checked.path())?;
            if prepared["name"] != name || prepared["version"] != version {
                return Err(invalid());
            }
            pkg = prepared;
            bytes
        }
    };
    let map = pkg.as_object_mut().ok_or_else(invalid)?;
    for k in [
        "link",
        "integrity",
        "inBundle",
        "dev",
        "devOptional",
        "optional",
        "peer",
        "extraneous",
        "_resolved",
        "_integrity",
        "_from",
    ] {
        map.shift_remove(k);
    }
    pkg["resolved"] = resolved.into();
    Ok((bytes, pkg))
}
/// Callers must gate local URLs on an explicit root dependency before fetching.
pub fn manifest(c: &Config, spec: &PackageSpec) -> Result<Value, String> {
    let resolved = resolve(c, spec)?;
    fetch(c, &resolved, None, Packing::Raw)
        .map(|(_, pkg)| pkg)
        .map_err(|e| e.to_string())
}
/// The caller must check the lock origin against the requested package.
pub fn tarball(c: &Config, resolved: &str) -> io::Result<Vec<u8>> {
    fetch(c, resolved, None, Packing::Raw).map(|(bytes, _)| bytes)
}

/// Pack a verified checkout using the caller's native, script-free packer.
/// As with tarball, the caller must have checked the requested lock origin.
pub fn tarball_with_pack(
    c: &Config,
    resolved: &str,
    mut pack: impl FnMut(&Path) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    fetch(c, resolved, None, Packing::Filtered(&mut pack)).map(|(bytes, _)| bytes)
}

/// Pack an explicitly allowed, origin-checked Git spec for libnpmpack.
/// The supplied packer must never run scripts. Dependency installation
/// and automatic lifecycle hooks still require a separate approved preparer.
pub fn tarball_for_pack(
    c: &Config,
    resolved: &str,
    mut pack: impl FnMut(&Path) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    fetch(c, resolved, None, Packing::ExplicitPack(&mut pack)).map(|(bytes, _)| bytes)
}

/// Format a hosted URL as pacote does when recording a Git reference. This is
/// not a transport selector. Fetching still goes through validate_remote.
pub fn repo_url(host: &modpkg_hosted_git_info::GitHost) -> String {
    let mode = if host.auth.is_some() || host.representation == "https" {
        "https"
    } else {
        "sshurl"
    };
    // pacote adds git+ itself. Some provider templates (SourceHut
    // HTTPS in particular) always render a plain transport URL.
    format!("git+{}", host.render(mode, true, false))
}

/// Replace the complete committish, including any previous fragment suffix.
/// This formatting helper does not authorize credentials or a fetch.
pub fn add_git_sha(raw: &str, sha: &str) -> String {
    let base = raw.split_once('#').map_or(raw, |(base, _)| base);
    let Some(host) = modpkg_hosted_git_info::from_url(base) else {
        return format!("{base}#{sha}");
    };
    let repr = if host.auth.is_some() || host.representation == "https" {
        "https"
    } else {
        "shortcut"
    };
    format!("{}#{sha}", host.render(repr, true, true))
}

/// Preserve a canonical SSH spelling for display only. This never chooses
/// a transport. The archive path calls pinned() again and rejects all SSH
/// URLs except the exact GitHub form translated to HTTPS.
fn display_pin(spec: &PackageSpec, sha: &str) -> Option<String> {
    if spec.kind != Kind::Git {
        return None;
    }
    if let Some(host) = modpkg_hosted_git_info::from_url(&spec.raw_spec) {
        if host.provider != "github" || host.auth.is_some() || host.representation == "https" {
            return None;
        }
        let repo = host.render("sshurl", false, true);
        let canonical = modpkg_hosted_git_info::github_lock_remote(&repo)?;
        return (origin(spec).ok()? == canonical).then(|| format!("{repo}#{sha}"));
    }
    let (repo, fragment) = spec.raw_spec.split_once('#')?;
    let url = url::Url::parse(repo).ok()?;
    if fragment != sha
        || !repo.starts_with("git+ssh://git@")
        || url.as_str() != repo
        || url.username() != "git"
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.host_str().is_none()
        || !url.path().ends_with(".git")
        || !url
            .path()
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/-._".contains(&c))
    {
        return None;
    }
    Some(spec.raw_spec.clone())
}

// A cloned git manifest never includes _integrity. Once tarball bytes
// are consumed, FileFetcher.packument can report their digest in dist.
struct GitPackage {
    data: Vec<u8>,
    manifest: Value,
    integrity: Value,
}

/// A single request keeps its resolved commit and archive together. Git
/// subdirectories are interpreted only in this explicit fetcher, never
/// inferred from a lock record missing a subdirectory binding.
pub struct GitFetcher<'a> {
    config: &'a Config,
    request: PackageSpec,
    from: String,
    subdir: Option<String>,
    resolved: Option<String>,
    preparation: Option<Preparation<'a>>,
    package: Option<GitPackage>,
    mismatch: Option<modpkg_git::CommitMismatch>,
}

impl<'a> GitFetcher<'a> {
    pub const TYPES: [&'static str; 1] = ["git"];
    pub fn new(config: &'a Config, spec: &PackageSpec) -> Result<Self, String> {
        if spec.git_subdir.is_some()
            && spec.raw_spec.split_once('#').is_some_and(|(_, fragment)| {
                // npm-package-arg keeps only the second colon-delimited
                // field. Never fetch a shorter path than the one requested.
                fragment.contains('\\')
                    || fragment.chars().any(char::is_control)
                    || fragment.split("::").any(|attr| {
                        attr.strip_prefix("path:")
                            .is_some_and(|path| path.contains(':'))
                    })
            })
        {
            return Err("EINVALIDGIT: invalid git subdirectory".into());
        }
        let mut request = spec.clone();
        let subdir = request
            .git_subdir
            .take()
            .map(|s| s.strip_prefix('/').unwrap_or(&s).to_owned());
        let pin = request
            .git_committish
            .as_deref()
            .filter(|sha| valid_sha(sha));
        let resolved = if let Some(display) = pin.and_then(|sha| display_pin(&request, sha)) {
            Some(display)
        } else {
            let remote = origin(&request)?;
            pin.map(|sha| format!("git+{remote}#{sha}"))
        };
        // Preserve the requested selector for manifest metadata. This
        // display string is never used to select a transport or revision.
        let saved = request.save_spec.as_ref().unwrap_or(&request.raw_spec);
        let from = modpkg_hosted_git_info::from_url(&request.raw_spec)
            .map(|host| host.render("shortcut", true, false))
            .unwrap_or_else(|| saved.clone());
        Ok(Self {
            config,
            request,
            from,
            subdir,
            resolved,
            preparation: None,
            package: None,
            mismatch: None,
        })
    }
    /// Resolve a provider shorthand using an application-local host registry.
    /// The caller supplies an authorized repository URL for those coordinates,
    /// never a shell command. The selected transport remains the lock origin.
    pub fn from_hosted(
        config: &'a Config,
        registry: &modpkg_hosted_git_info::HostRegistry,
        shorthand: &str,
        target: impl FnOnce(&modpkg_hosted_git_info::GitHost) -> Option<String>,
    ) -> Result<Self, String> {
        Self::from_hosted_targets(
            config,
            registry,
            shorthand,
            |host| Ok(target(host)),
            |_| None,
        )
    }

    /// An application may explicitly supply another target if its provider
    /// has no primary endpoint. A failed lookup is final, including a
    /// connection error. Neither target is tried after a failed checkout.
    pub fn from_hosted_targets(
        config: &'a Config,
        registry: &modpkg_hosted_git_info::HostRegistry,
        shorthand: &str,
        primary: impl FnOnce(
            &modpkg_hosted_git_info::GitHost,
        ) -> Result<Option<String>, modpkg_git::GitError>,
        alternate: impl FnOnce(&modpkg_hosted_git_info::GitHost) -> Option<String>,
    ) -> Result<Self, String> {
        let invalid = || "EINVALIDGIT: invalid hosted shorthand".to_string();
        let (prefix, _) = shorthand.split_once(':').ok_or_else(invalid)?;
        let (name, shorthand) = if let Some((name, _)) = prefix.rsplit_once('@') {
            if name.is_empty()
                || modpkg_npm_package_arg::resolve(Some(name), "*", Path::new(".")).is_err()
            {
                return Err(invalid());
            }
            (Some(name), &shorthand[name.len() + 1..])
        } else {
            (None, shorthand)
        };
        let (base, fragment) = shorthand.split_once('#').unwrap_or((shorthand, ""));
        let (provider, path) = base.split_once(':').ok_or_else(invalid)?;
        if provider.is_empty()
            || !provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || path.split('/').any(|part| {
                matches!(part, "" | "." | "..")
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
            })
            || fragment.contains(['#', '\\'])
            || fragment.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let host = registry.from_url(shorthand).ok_or_else(invalid)?;
        if host.auth.is_some()
            || host.representation != "shortcut"
            || host.render("shortcut", true, true) != base
        {
            return Err(invalid());
        }
        let raw = primary(&host)
            .map_err(|err| err.class_name().to_string())?
            .or_else(|| alternate(&host))
            .ok_or_else(|| format!("No git url for {base}"))?;
        let remote = validate_remote(&raw).map_err(|e| e.to_string())?;
        let mut spec = format!("git+{remote}");
        if !fragment.is_empty() {
            spec.push('#');
            spec.push_str(fragment);
        }
        let request =
            modpkg_npm_package_arg::resolve(name, &spec, Path::new(".")).map_err(|_| invalid())?;
        if origin(&request)? != remote.as_str() {
            return Err("EINVALIDGIT: hosted target changed origin".into());
        }
        let mut fetcher = Self::new(config, &request)?;
        fetcher.from = host.render("shortcut", true, false);
        Ok(fetcher)
    }

    fn require_hosted_pin(&self, resolved: &str) -> Result<(), String> {
        if self.resolved.as_deref() != Some(resolved) || self.subdir.is_some() {
            return Err("EGITCHECKOUT: hosted archive requires matching origin and commit".into());
        }
        Ok(())
    }

    /// Use a trusted provider snapshot without enabling network access,
    /// registry fallback or implicit script execution. Both the canonical
    /// resolved URL including the commit and the SHA-512 digest are required.
    pub fn from_hosted_archive(
        config: &'a Config,
        registry: &modpkg_hosted_git_info::HostRegistry,
        shorthand: &str,
        target: impl FnOnce(&modpkg_hosted_git_info::GitHost) -> Option<String>,
        archive: HostedArchive<'a>,
        list: &'a super::dir::Packlist<'a>,
    ) -> Result<Self, String> {
        let mut source = Self::from_hosted(config, registry, shorthand, target)?;
        source.require_hosted_pin(archive.resolved)?;
        let digest = modpkg_ssri::from_data(archive.data, "sha512").map_err(|e| e.to_string())?;
        if digest.to_string() != archive.integrity {
            return Err("EINTEGRITY: hosted archive digest mismatch".into());
        }
        source.preparation = Some(Preparation {
            hosted: Some(archive.data),
            run: None,
            links: &[],
            parent: None,
            list,
        });
        Ok(source)
    }

    /// Explicitly allow a checkout of the same pinned repository if the
    /// provider returned a 404 or a verified non-gzip response. Never switch
    /// protocols or retry integrity, extraction or preparation failures.
    pub fn from_hosted_response(
        config: &'a Config,
        registry: &modpkg_hosted_git_info::HostRegistry,
        shorthand: &str,
        target: impl FnOnce(&modpkg_hosted_git_info::GitHost) -> Option<String>,
        response: HostedResponse<'a>,
        list: &'a super::dir::Packlist<'a>,
    ) -> Result<Self, String> {
        let mut source = match response {
            HostedResponse::Archive(archive) => {
                let gzip = archive.data.starts_with(&[0x1f, 0x8b]);
                let source =
                    Self::from_hosted_archive(config, registry, shorthand, target, archive, list)?;
                if gzip {
                    return Ok(source);
                }
                source
            }
            HostedResponse::Http { resolved, status } => {
                if status != 404 {
                    return Err(format!("E{status}: hosted archive request failed"));
                }
                let source = Self::from_hosted(config, registry, shorthand, target)?;
                source.require_hosted_pin(resolved)?;
                source
            }
        };
        source.preparation = Some(Preparation {
            hosted: None,
            run: None,
            links: &[],
            parent: None,
            list,
        });
        Ok(source)
    }

    /// npm RFC 525. A caller's tarball integrity cannot identify a Git
    /// checkout. Never log the underlying URL or any user-supplied metadata.
    pub fn with_integrity(self, integrity: Option<&str>, log: impl FnOnce(&str, &str)) -> Self {
        if integrity.is_some_and(|pin| !pin.is_empty()) {
            log("warn", "skipping integrity check for git dependency");
        }
        self
    }
    /// The caller authorizes and runs hooks in the extracted copy.
    pub fn with_preparer(
        mut self,
        run: &'a Runner<'a>,
        list: &'a super::dir::Packlist<'a>,
    ) -> Self {
        self.preparation = Some(Preparation {
            hosted: self.preparation.and_then(|plan| plan.hosted),
            run: Some(run),
            parent: self.preparation.and_then(|plan| plan.parent),
            list,
            links: self.preparation.map(|plan| plan.links).unwrap_or_default(),
        });
        self.package = None;
        self
    }

    /// Run an approved preparer in a private checkout under an existing,
    /// caller-owned workspace. Resolving and fetching still use the same pins.
    pub fn with_preparer_in(
        self,
        parent: &'a Path,
        run: &'a Runner<'a>,
        list: &'a super::dir::Packlist<'a>,
    ) -> Self {
        let mut fetcher = self.with_preparer(run, list);
        if let Some(plan) = &mut fetcher.preparation {
            plan.parent = Some(parent);
        }
        fetcher
    }

    /// Allow specific top-level gitlinks from trusted file URLs. The root
    /// must also be local. This does not authorize any lifecycle scripts.
    pub fn with_local_submodules(
        mut self,
        links: &'a [(&'a str, &'a str)],
        list: &'a super::dir::Packlist<'a>,
    ) -> Result<Self, String> {
        if self.subdir.is_some()
            || self.preparation.is_some_and(|plan| plan.hosted.is_some())
            || !origin(&self.request)?.starts_with("file:///")
            || links.is_empty()
            || links
                .iter()
                .any(|(_, remote)| !validate_remote(remote).is_ok_and(|url| url.scheme() == "file"))
        {
            return Err("ENOTSUP: local gitlinks require explicit file URLs".into());
        }
        self.preparation = Some(Preparation {
            hosted: None,
            run: self.preparation.and_then(|plan| plan.run),
            parent: self.preparation.and_then(|plan| plan.parent),
            links,
            list,
        });
        self.package = None;
        Ok(self)
    }

    pub fn checkout_mismatch(&self) -> Option<&modpkg_git::CommitMismatch> {
        self.mismatch.as_ref()
    }

    pub fn resolved_sha(&self) -> Option<&str> {
        self.resolved
            .as_deref()?
            .split_once('#')
            .map(|(_, sha)| sha)
    }
    pub fn resolve(&mut self) -> Result<&str, String> {
        if self.resolved.is_none() {
            self.resolved = Some(resolve(self.config, &self.request)?);
        }
        Ok(self.resolved.as_deref().unwrap())
    }
    fn load(&mut self) -> Result<&mut GitPackage, String> {
        if self.package.is_none() {
            let resolved = self.resolve()?.to_string();
            self.mismatch = None;
            let (data, mut pkg) = fetch(
                self.config,
                &resolved,
                self.subdir.as_deref(),
                self.preparation.map_or(Packing::Raw, Packing::Prepared),
            )
            .map_err(|e| {
                self.mismatch = e
                    .get_ref()
                    .and_then(|cause| cause.downcast_ref::<modpkg_git::CommitMismatch>())
                    .cloned();
                e.to_string()
            })?;
            pkg["_id"] = format!(
                "{}@{}",
                pkg["name"].as_str().unwrap(),
                pkg["version"].as_str().unwrap()
            )
            .into();
            pkg["_resolved"] = resolved.into();
            pkg["_from"] = self.from.clone().into();
            if self.preparation.is_some_and(|plan| plan.hosted.is_some()) {
                pkg["_integrity"] = modpkg_ssri::from_data(&data, "sha512")
                    .map_err(|e| e.to_string())?
                    .to_string()
                    .into();
            }
            self.package = Some(GitPackage {
                data,
                integrity: pkg["_integrity"].clone(),
                manifest: pkg,
            });
        }
        Ok(self.package.as_mut().unwrap())
    }
    fn load_tarball(&mut self) -> Result<&GitPackage, String> {
        let pkg = self.load()?;
        if pkg.integrity.is_null() {
            pkg.integrity = super::registry::download_integrity(&pkg.data, &Value::Null)?.into();
        }
        Ok(pkg)
    }
    pub fn manifest(&mut self) -> Result<&Value, String> {
        Ok(&self.load()?.manifest)
    }
    pub fn packument(&mut self, tag: &str) -> Result<Value, String> {
        let pkg = self.load()?;
        super::file::packument_with_integrity(&pkg.manifest, tag, &pkg.integrity)
    }
    pub fn tarball(&mut self) -> Result<&[u8], String> {
        Ok(&self.load_tarball()?.data)
    }
    pub fn extract(&mut self, dest: &Path) -> Result<Value, String> {
        let pkg = self.load_tarball()?;
        super::extract(&pkg.data, dest).map_err(|e| e.to_string())?;
        Ok(json!({
            "resolved":pkg.manifest["_resolved"],
            "integrity":pkg.integrity,
            "from":pkg.manifest["_from"]
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::no_install_work;
    use serde_json::json;

    // npm/pacote v22.0.1 lib/git.js manifest() delegates to package-json
    // and npm/cli 7acc3775 json-parse-even-better-errors strips /^\uFEFF/.
    #[test]
    fn checkout_manifest_strips_only_an_initial_bom() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("package.json");
        let pkg = json!({"name":"demo","version":"1.0.0","scripts":{"prepare":"build"}});
        for prefix in ["", "\u{feff}", "\u{feff}\u{feff}", " \u{feff}"] {
            let text = format!("{prefix}{pkg}");
            std::fs::write(&file, &text).unwrap();
            let result = super::checkout_manifest(tmp.path());
            if prefix.is_empty() || prefix == "\u{feff}" {
                assert_eq!(result.unwrap(), pkg);
            } else {
                assert!(result.is_err());
            }
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
    }

    #[test]
    fn local_pack_shortcut_does_not_approve_install_work() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let local = "file:///repo";
        let pkg = json!({"scripts":{"build":"exit 93","prepack":"exit 94"}});
        assert!(no_install_work(local, root, &pkg).unwrap());
        assert!(!no_install_work("https://example.invalid/repo.git", root, &pkg).unwrap());
        for key in [
            "prepare",
            "preinstall",
            "install",
            "postinstall",
            "prepublish",
        ] {
            let mut needs_hook = pkg.clone();
            needs_hook["scripts"][key] = "exit 95".into();
            assert!(!no_install_work(local, root, &needs_hook).unwrap());
        }
        for key in ["dependencies", "devDependencies", "workspaces", "overrides"] {
            let mut needs_install = pkg.clone();
            needs_install[key] = json!({"other":"1"});
            assert!(!no_install_work(local, root, &needs_install).unwrap());
        }
        for file in [
            ".npmrc",
            "binding.gyp",
            "package-lock.json",
            "npm-shrinkwrap.json",
        ] {
            let path = root.join(file);
            std::fs::write(&path, "{}").unwrap();
            assert!(!no_install_work(local, root, &pkg).unwrap());
            std::fs::remove_file(path).unwrap();
        }
    }
}
