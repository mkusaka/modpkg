//! Linux-only experiment. The expanded file is never an authority, even for
//! a warm hit. Replay the verified archive over an isolated destination.
//! No executable, nested or arbitrary paths are accepted by this probe.
use super::{VerifiedContent, extract_verified, matches_install};
use modpkg_ssri::Integrity;
use rustix::fs::{Mode, OFlags, ioctl_ficlone, open, openat};
use std::{
    env,
    fs::{self, File, Permissions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
    process::Command,
    time::Instant,
};

const SIZE: usize = 4 * 1024 * 1024;
const CHILD: &str = "MODPKG_TEST_EXPANDED_PIN";

fn snapshot(source: &Path, stage: &Path, archive: VerifiedContent) -> io::Result<&'static str> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let root = open(source, flags | OFlags::DIRECTORY, Mode::empty())?;
    let file = File::from(openat(&root, "payload", flags, Mode::empty())?);
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.mode() & 0o7777 != 0o644 || m.len() != SIZE as u64 {
        return Err(io::Error::other("ineligible candidate"));
    }

    let mut dest = File::create_new(stage.join("payload"))?;
    let method = if ioctl_ficlone(&dest, &file).is_ok() {
        "reflink"
    } else {
        io::copy(&mut file.take(SIZE as u64 + 1), &mut dest)?;
        "copy"
    };
    dest.set_permissions(Permissions::from_mode(0o644))?;
    drop(dest);
    if !matches_install(archive, stage)? {
        return Err(io::Error::other("expanded contents changed"));
    }
    Ok(method)
}

// Keep the private parent alive until the caller accepts or discards the result.
fn trial(
    root: &Path,
    pin: &Integrity,
    reuse: bool,
) -> io::Result<(tempfile::TempDir, &'static str)> {
    let archive = File::open(root.join("archive.tgz"))?;
    let content = VerifiedContent::from_reader(archive, pin, None)?;
    let private = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()?;
    let stage = private.path().join("stage");
    fs::create_dir(&stage)?;
    fs::set_permissions(&stage, Permissions::from_mode(0o755))?;
    let method = if reuse {
        snapshot(&root.join("candidate"), &stage, content)?
    } else {
        extract_verified(content, "", &stage, None)?;
        "extract"
    };
    Ok((private, method))
}

fn measure(pin: &Integrity) {
    let mut times = [Vec::new(), Vec::new()];
    let mut methods = [""; 2];
    for round in 0..7 {
        for reuse in [round % 2 == 0, round % 2 != 0] {
            let start = Instant::now();
            let (result, method) = trial(Path::new("."), pin, reuse).unwrap();
            let i = usize::from(reuse);
            times[i].push(start.elapsed().as_nanos());
            if round == 0 {
                methods[i] = method;
            }
            assert_eq!(method, methods[i]);
            let path = result.path().join("stage/payload");
            assert_eq!(fs::read(&path).unwrap(), vec![0x5a; SIZE]);
            fs::write(path, b"mutated destination").unwrap();
        }
    }
    for (method, mut samples) in methods.into_iter().zip(times) {
        samples.sort_unstable();
        println!(
            "cross_process method={method} bytes={SIZE} trials=7 median_ns={}",
            samples[3]
        );
    }
}

#[test]
fn measure_cross_process_replay() {
    if let Ok(raw) = env::var(CHILD) {
        measure(&Integrity::parse(&raw).unwrap());
        return;
    }
    let private = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = private.path();
    let payload = vec![0x5a; SIZE];
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(payload.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    tar.append_data(&mut header, "package/payload", &payload[..])
        .unwrap();
    let mut bytes = tar.into_inner().unwrap().finish().unwrap();
    let raw = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    let pin = Integrity::parse(&raw).unwrap();
    let archive = root.join("archive.tgz");
    fs::write(&archive, &bytes).unwrap();
    let candidate = root.join("candidate");
    fs::create_dir(&candidate).unwrap();
    let original = VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
    extract_verified(original, &raw, &candidate, None).unwrap();

    // A second process has no access to an in-memory extraction slot.
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "extracted::replay::measure_cross_process_replay",
            "--nocapture",
        ])
        .env_clear()
        .env("TMPDIR", env::temp_dir())
        .env(CHILD, &raw)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(report.contains("cross_process method=extract "));
    assert_eq!(report.matches("cross_process method=").count(), 2);
    if let Ok(method) = env::var("MODPKG_EXPECT_MATERIALIZATION") {
        assert!(report.contains(&format!("cross_process method={method} ")));
    }
    print!("{report}");

    let file = candidate.join("payload");
    let attempt = || trial(root, &pin, true);
    let isolated = attempt().unwrap().0;
    fs::write(&file, vec![0x5b; SIZE]).unwrap();
    assert!(attempt().is_err());
    assert_eq!(
        fs::read(isolated.path().join("stage/payload")).unwrap(),
        payload
    );
    assert!(trial(root, &pin, false).is_ok());
    let saved = root.join("saved");
    fs::write(&saved, &payload).unwrap();
    fs::remove_file(&file).unwrap();
    symlink(&saved, &file).unwrap();
    assert!(attempt().is_err());
    fs::remove_file(&file).unwrap();
    fs::hard_link(&saved, &file).unwrap();
    assert!(attempt().is_err());
    fs::remove_file(&saved).unwrap();
    fs::set_permissions(&file, Permissions::from_mode(0o755)).unwrap();
    assert!(attempt().is_err());
    fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
    assert!(attempt().is_ok());
    bytes[0] ^= 1;
    fs::write(&archive, bytes).unwrap();
    assert!(attempt().is_err());
    fs::remove_file(&archive).unwrap();
    assert!(attempt().is_err());
}
