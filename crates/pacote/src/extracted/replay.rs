//! Linux-only experiment. Expanded content is never an authority, even for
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

const COUNT: &str = "MODPKG_TEST_EXPANDED_COUNT";

fn filename(index: usize) -> String {
    format!("payload-{index}")
}

fn snapshot(
    source: &Path,
    stage: &Path,
    archive: VerifiedContent,
    count: usize,
) -> io::Result<&'static str> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let root = open(source, flags | OFlags::DIRECTORY, Mode::empty())?;
    let size = (SIZE / count) as u64;
    let mut clones = 0;
    for index in 0..count {
        let name = filename(index);
        let file = File::from(openat(&root, name.as_str(), flags, Mode::empty())?);
        let m = file.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.mode() & 0o7777 != 0o644 || m.len() != size {
            return Err(io::Error::other("ineligible candidate"));
        }
        let mut dest = File::create_new(stage.join(name))?;
        if ioctl_ficlone(&dest, &file).is_ok() {
            clones += 1;
        } else {
            io::copy(&mut file.take(size + 1), &mut dest)?;
        }
        dest.set_permissions(Permissions::from_mode(0o644))?;
    }
    if !matches_install(archive, stage)? {
        return Err(io::Error::other("expanded contents changed"));
    }
    Ok(match clones {
        0 => "copy",
        n if n == count => "reflink",
        _ => "mixed",
    })
}

// Keep the private parent alive until the caller accepts or discards the result.
fn trial(
    root: &Path,
    pin: &Integrity,
    count: usize,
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
        snapshot(&root.join("candidate"), &stage, content, count)?
    } else {
        extract_verified(content, "", &stage, None)?;
        "extract"
    };
    Ok((private, method))
}

fn check_output(stage: &Path, count: usize) {
    assert_eq!(fs::read_dir(stage).unwrap().count(), count);
    for index in 0..count {
        let actual = fs::read(stage.join(filename(index))).unwrap();
        assert_eq!(actual, vec![0x5a ^ index as u8; SIZE / count]);
    }
    fs::write(stage.join(filename(0)), b"mutated destination").unwrap();
}

fn measure(pin: &Integrity, count: usize) {
    let mut times = [Vec::new(), Vec::new()];
    let mut methods = [""; 2];
    for round in 0..7 {
        for reuse in [round % 2 == 0, round % 2 != 0] {
            let start = Instant::now();
            let (result, method) = trial(Path::new("."), pin, count, reuse).unwrap();
            let i = usize::from(reuse);
            times[i].push(start.elapsed().as_nanos());
            if round == 0 {
                methods[i] = method;
            }
            assert_eq!(method, methods[i]);
            check_output(&result.path().join("stage"), count);
        }
    }
    // Exercise the public descriptor API in the independent reader as well.
    // The bounded implementation must reject the slower many-file shape.
    let input = File::open("archive.tgz").unwrap();
    let content = VerifiedContent::from_reader(input, pin, None).unwrap();
    let root = File::open("candidate").unwrap();
    let candidate = super::stage::stage_verified(content, Some(&root)).unwrap();
    let eligible = count == 1
        && candidate.path().metadata().unwrap().mode() & 0o7777 == 0o755
        && fs::metadata("candidate/payload-0").unwrap().mode() & 0o7777 == 0o644;
    assert_eq!(candidate.reused(), eligible);
    check_output(candidate.path(), count);
    for (method, mut samples) in methods.into_iter().zip(times) {
        samples.sort_unstable();
        println!(
            "cross_process method={method} bytes={SIZE} files={count} trials=7 median_ns={}",
            samples[3]
        );
    }
}

#[test]
fn measure_cross_process_replay() {
    if let Ok(raw) = env::var(CHILD) {
        let count = env::var(COUNT).unwrap().parse().unwrap();
        assert!(matches!(count, 1 | 256));
        measure(&Integrity::parse(&raw).unwrap(), count);
        return;
    }
    for count in [1, 256] {
        exercise(count);
    }
}

fn exercise(count: usize) {
    let private = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = private.path();
    let payload = vec![0x5a; SIZE / count];
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(payload.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    for index in 0..count {
        let data = vec![0x5a ^ index as u8; payload.len()];
        let path = format!("package/{}", filename(index));
        tar.append_data(&mut header, path, &data[..]).unwrap();
    }
    let mut bytes = tar.into_inner().unwrap().finish().unwrap();
    let raw = modpkg_ssri::from_data(&bytes, "sha512")
        .unwrap()
        .to_string();
    let pin = Integrity::parse(&raw).unwrap();
    let archive = root.join("archive.tgz");
    fs::write(&archive, &bytes).unwrap();
    let candidate = root.join("candidate");
    let mut seeds = [0; 7];
    for (round, elapsed) in seeds.iter_mut().enumerate() {
        let start = Instant::now();
        let (result, _) = trial(root, &pin, count, false).unwrap();
        fs::rename(result.path().join("stage"), &candidate).unwrap();
        *elapsed = start.elapsed().as_nanos();
        if round != 6 {
            fs::remove_dir_all(&candidate).unwrap();
        }
    }
    seeds.sort_unstable();
    println!(
        "cross_process method=seed bytes={SIZE} files={count} trials=7 median_ns={}",
        seeds[3]
    );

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
        .env(COUNT, count.to_string())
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

    let file = candidate.join(filename(0));
    let attempt = || trial(root, &pin, count, true);
    let isolated = attempt().unwrap().0;
    fs::write(&file, vec![0x5b; payload.len()]).unwrap();
    assert!(attempt().is_err());
    assert_eq!(
        fs::read(isolated.path().join("stage").join(filename(0))).unwrap(),
        payload
    );
    assert!(trial(root, &pin, count, false).is_ok());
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
