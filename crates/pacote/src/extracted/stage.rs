//! Explicit, caller-owned candidates. This module neither names nor populates a
//! persistent cache. Callers choose a directory descriptor for each archive.
//! The CLI does not consult this API automatically.
//!
//! Only flat, non-executable packages with up to eight regular files, at
//! least one 4 MiB file and at most 32 MiB total can benefit. All other
//! shapes use normal verified extraction. The caller remains responsible for
//! source authorization and for choosing a trusted temporary filesystem.
use super::{VerifiedContent, compare, extract_verified};
use rustix::fs::{Dir, Mode, OFlags, openat};
use std::{
    fs::{self, File, Permissions},
    io::{self, Read},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

/// A verified package directory owned by a private temporary parent.
/// Dropping the stage removes both. Keep the owner alive while using the path.
pub struct VerifiedStage {
    _owner: tempfile::TempDir,
    path: PathBuf,
    reused: bool,
}

impl VerifiedStage {
    fn new() -> io::Result<Self> {
        let owner = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir()?;
        let path = owner.path().join("package");
        fs::create_dir(&path)?;
        Ok(Self {
            _owner: owner,
            path,
            reused: false,
        })
    }

    /// The package directory. Its private parent is removed on drop.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether an isolated candidate passed full archive verification.
    pub fn reused(&self) -> bool {
        self.reused
    }
}

/// Try the caller's previously expanded directory only after obtaining a
/// verified archive. On any unsupported shape, mismatch or filesystem error,
/// discard the entire tentative output and extract from the original snapshot.
/// Passing `None` always extracts afresh. No candidate files are modified.
/// The caller is responsible for persisting any copy for the next process.
pub fn stage_verified(
    mut archive: VerifiedContent,
    candidate: Option<&File>,
) -> io::Result<VerifiedStage> {
    if let Some(root) = candidate {
        let mut stage = VerifiedStage::new()?;
        if snapshot(root, &stage.path).is_ok()
            && compare(&mut archive, &stage.path, true, None).unwrap_or(false)
        {
            stage.reused = true;
            return Ok(stage);
        }
    }
    let stage = VerifiedStage::new()?;
    extract_verified(archive, "", &stage.path, None)?;
    Ok(stage)
}

fn snapshot(root: &File, stage: &Path) -> io::Result<()> {
    let uid = rustix::process::geteuid().as_raw();
    let dir = root.metadata()?;
    if !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o022 != 0 {
        return Err(io::Error::other("ineligible candidate directory"));
    }

    // Bound work before creating any files. Never enumerate a nested tree or
    // derive a destination outside this private stage from a cache entry.
    let mut files = Vec::new();
    let mut remaining = 32 * 1024 * 1024_u64;
    for entry in Dir::read_from(root)? {
        let entry = entry?;
        let name = entry.file_name().to_str().map_err(io::Error::other)?;
        if matches!(name, "." | "..") {
            continue;
        }
        if files.len() >= 8
            || name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return Err(io::Error::other("ineligible candidate entry"));
        }
        // O_PATH pins even a concurrently replaced entry without activating
        // devices or blocking on pipes. Reopen only a pinned regular file.
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let handle = File::from(openat(root, name, flags, Mode::empty())?);
        let m = handle.metadata()?;
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != uid
            || m.mode() & 0o7777 != 0o644
            || m.dev() != dir.dev()
        {
            return Err(io::Error::other("ineligible candidate file"));
        }
        remaining = remaining
            .checked_sub(m.len())
            .ok_or_else(|| io::Error::other("candidate too large"))?;
        files.push((name.to_owned(), handle, m.len()));
    }
    if !files.iter().any(|(_, _, size)| *size >= 4 * 1024 * 1024) {
        return Err(io::Error::other("no large regular file"));
    }
    for (name, handle, size) in files {
        let source = File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
        let mut output = File::create_new(stage.join(name))?;
        // Unlike cloning the entire inode, a bounded range cannot be enlarged
        // by a racing cache writer. A short copy is always a miss.
        if io::copy(&mut source.take(size), &mut output)? != size {
            return Err(io::Error::other("short candidate copy"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_ssri::Integrity;
    use std::{os::unix::fs::symlink, time::Instant};

    const SIZE: usize = 4 * 1024 * 1024;
    const MANIFEST: &[u8] = br#"{"name":"sample","version":"1.0.0"}"#;

    fn fixture() -> (Vec<u8>, Integrity) {
        let bytes = vec![0x5a; SIZE];
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        for (name, data) in [("package.json", MANIFEST), ("data", &bytes[..])] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, format!("package/{name}"), data)
                .unwrap();
        }
        let data = tar.into_inner().unwrap().finish().unwrap();
        let hash = modpkg_ssri::from_data(&data, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        (data, pin)
    }

    fn check(stage: &VerifiedStage) {
        let dir = stage.path();
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
        assert_eq!(fs::read(dir.join("package.json")).unwrap(), MANIFEST);
        assert_eq!(fs::read(dir.join("data")).unwrap(), vec![0x5a; SIZE]);
        for name in ["package.json", "data"] {
            let meta = dir.join(name).symlink_metadata().unwrap();
            assert!(meta.is_file());
            assert_eq!(meta.nlink(), 1);
        }
    }

    #[test]
    fn candidate_replay_is_private_and_restarts_after_any_drift() {
        let (data, pin) = fixture();
        let archive = || VerifiedContent::from_reader(&data[..], &pin, None).unwrap();
        let seed = stage_verified(archive(), None).unwrap();
        let root = seed.path();
        let source = File::open(root).unwrap();
        let retain = || stage_verified(archive(), Some(&source)).unwrap();
        let isolated = retain();
        check(&isolated);
        let fallback = || {
            let stage = retain();
            assert!(!stage.reused());
            check(&stage);
        };
        let payload = root.join("data");
        fs::write(&payload, vec![0x5b; SIZE]).unwrap();
        fallback();
        check(&isolated);
        fs::write(&payload, vec![0x5a; SIZE]).unwrap();
        let manifest = root.join("package.json");
        let extra = root.join("extra");
        fs::write(&extra, b"extra").unwrap();
        fallback();
        fs::remove_file(&extra).unwrap();
        fs::create_dir(&extra).unwrap();
        fallback();
        fs::remove_dir(&extra).unwrap();
        fs::set_permissions(&manifest, Permissions::from_mode(0o755)).unwrap();
        fallback();
        fs::remove_file(&manifest).unwrap();
        fallback();
        let other = tempfile::tempdir().unwrap();
        let target = other.path().join("target");
        fs::write(&target, MANIFEST).unwrap();
        symlink(&target, &manifest).unwrap();
        fallback();
        fs::remove_file(&manifest).unwrap();
        fs::hard_link(&target, &manifest).unwrap();
        fallback();
        assert_eq!(fs::read(target).unwrap(), MANIFEST);
        let bad = b"not a tar archive";
        let hash = modpkg_ssri::from_data(bad, "sha512").unwrap();
        let malformed = Integrity::parse(&hash.to_string()).unwrap();
        let content = VerifiedContent::from_reader(&bad[..], &malformed, None).unwrap();
        assert!(stage_verified(content, Some(&source)).is_err());
        assert!(VerifiedContent::from_reader(&bad[..], &pin, None).is_err());
    }

    #[test]
    fn measure_verified_stage() {
        let (data, pin) = fixture();
        let archive = || VerifiedContent::from_reader(&data[..], &pin, None).unwrap();
        let seed = stage_verified(archive(), None).unwrap();
        let source = File::open(seed.path()).unwrap();
        let eligible = seed.path().metadata().unwrap().mode() & 0o7777 == 0o755
            && seed.path().join("data").metadata().unwrap().mode() & 0o7777 == 0o644;
        let mut times = [Vec::new(), Vec::new()];
        for round in 0..7 {
            for reuse in [round % 2 == 0, round % 2 != 0] {
                let start = Instant::now();
                let stage = stage_verified(archive(), reuse.then_some(&source)).unwrap();
                times[usize::from(reuse)].push(start.elapsed().as_nanos());
                assert_eq!(stage.reused(), reuse && eligible);
                check(&stage);
                fs::write(stage.path().join("data"), b"changed").unwrap();
            }
        }
        check(&seed);
        for (reuse, mut samples) in times.into_iter().enumerate() {
            samples.sort_unstable();
            println!(
                "verified_stage reuse={reuse} eligible={eligible} trials=7 median_ns={}",
                samples[3]
            );
        }
    }
}
