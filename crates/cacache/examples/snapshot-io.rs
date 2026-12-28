//! Compare the two one-pass SRI copy buffers on ordinary files. This
//! forces the streaming path independently of filesystem clone support.
use modpkg_ssri::{Integrity, IntegrityStream};
use std::{
    io::{Read, Seek, Write},
    time::Instant,
};

// Count calls into the unbuffered File API on every platform. These need
// not be identical to the kernel calls measured separately on Linux.
struct Counted<'a> {
    file: &'a std::fs::File,
    calls: usize,
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.calls += 1;
        self.file.read(buf)
    }
}

impl Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.calls += 1;
        self.file.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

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
    let mut file_reads = [Vec::new(), Vec::new()];
    let mut file_writes = [Vec::new(), Vec::new()];
    let mut checked = Vec::with_capacity(bytes.len());
    for round in 0..samples {
        for large in [round % 2 == 1, round % 2 == 0] {
            let index = usize::from(large);
            let mut snapshot = tempfile::tempfile()?;
            source.rewind()?;
            let mut input = Counted {
                file: &source,
                calls: 0,
            };
            let mut output = Counted {
                file: &snapshot,
                calls: 0,
            };
            // Subtract the calls required to sample this thread's own counters.
            let calibration = counters();
            let before = counters();
            let start = Instant::now();
            let mut stream = IntegrityStream::new(&["sha512"])?;
            if large {
                stream.copy_large_to(&mut input, &mut output)?;
            } else {
                stream.copy_to(&mut input, &mut output)?;
            }
            stream.finish(Some(&pin), Some(bytes.len() as u64))?;
            let duration = start.elapsed();
            if let (Some((r0, w0)), Some((r1, w1)), Some((r2, w2))) =
                (calibration, before, counters())
            {
                reads[index].push((r2 - r1).saturating_sub(r1 - r0));
                writes[index].push((w2 - w1).saturating_sub(w1 - w0));
            }
            file_reads[index].push(input.calls);
            file_writes[index].push(output.calls);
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
            "snapshot_io mode={label} bytes={} trials={samples} median_ns={median} reads={:?} writes={:?} file_reads={:?} file_writes={:?}",
            bytes.len(),
            reads[i],
            writes[i],
            file_reads[i],
            file_writes[i]
        );
    }
    for mut counts in [file_reads, file_writes] {
        for group in &mut counts {
            group.sort_unstable();
        }
        assert!(counts[1][samples / 2] < counts[0][samples / 2]);
    }
    Ok(())
}
