//! Compare the two one-pass SRI copy buffers on ordinary files. This
//! forces the streaming path independently of filesystem clone support.
use modpkg_ssri::{Integrity, IntegrityStream};
use std::{
    io::{Read, Seek, Write},
    time::Instant,
};

fn counters() -> Option<(u64, u64)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let values = std::fs::read_to_string("/proc/thread-self/io").ok()?;
    let count = |field: &str| {
        values
            .lines()
            .find_map(|line| line.strip_prefix(field))?
            .trim()
            .parse()
            .ok()
    };
    Some((count("syscr:")?, count("syscw:")?))
}

fn main() -> std::io::Result<()> {
    let bytes = vec![0x57; 4 * 1024 * 1024 + 4096];
    let hash = modpkg_ssri::from_data(&bytes, "sha512")?;
    let pin = Integrity::parse(&hash.to_string())?;
    let mut source = tempfile::tempfile()?;
    source.write_all(&bytes)?;
    source.sync_all()?;
    let samples = 8;
    let mut elapsed = [Vec::new(), Vec::new()];
    let mut reads = [Vec::new(), Vec::new()];
    let mut writes = [Vec::new(), Vec::new()];
    let mut checked = Vec::with_capacity(bytes.len());
    for round in 0..samples {
        for large in [round % 2 == 1, round % 2 == 0] {
            let index = usize::from(large);
            let mut snapshot = tempfile::tempfile()?;
            source.rewind()?;
            // Subtract the calls required to sample this thread's own counters.
            let calibration = counters();
            let before = counters();
            let start = Instant::now();
            let mut stream = IntegrityStream::new(&["sha512"])?;
            if large {
                stream.copy_large_to(&source, &snapshot)?;
            } else {
                stream.copy_to(&source, &snapshot)?;
            }
            stream.finish(Some(&pin), Some(bytes.len() as u64))?;
            let duration = start.elapsed();
            if let (Some((r0, w0)), Some((r1, w1)), Some((r2, w2))) =
                (calibration, before, counters())
            {
                reads[index].push((r2 - r1).saturating_sub(r1 - r0));
                writes[index].push((w2 - w1).saturating_sub(w1 - w0));
            }
            elapsed[index].push(duration.as_nanos());
            checked.clear();
            snapshot.rewind()?;
            snapshot.read_to_end(&mut checked)?;
            assert!(checked == bytes);
        }
    }
    for (i, label) in ["standard", "large"].iter().enumerate() {
        elapsed[i].sort_unstable();
        let middle = samples / 2;
        let median = (elapsed[i][middle - 1] + elapsed[i][middle]) / 2;
        println!(
            "snapshot_io mode={label} bytes={} trials={samples} median_ns={median} reads={:?} writes={:?}",
            bytes.len(),
            reads[i],
            writes[i]
        );
    }
    Ok(())
}
