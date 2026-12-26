//! Compare the tab-separated synthetic vectors emitted by semver-diff.cjs.
use modpkg_node_semver::{Options, subset_with, valid_range_with};
use std::{
    io::{self, BufRead},
    process::ExitCode,
};

fn main() -> io::Result<ExitCode> {
    let (mut subsets, mut ranges, mut mismatches) = (0, 0, 0);
    for line in io::stdin().lock().lines() {
        let line = line?;
        let fields: Vec<_> = line.split('\t').collect();
        let [kind, mode, a, b, expected] = fields[..] else {
            return Err(io::Error::other("Malformed comparison row"));
        };
        let mode = mode
            .parse::<u8>()
            .ok()
            .filter(|m| *m < 4)
            .ok_or_else(|| io::Error::other("Invalid option mode"))?;
        let options = Options {
            loose: mode & 1 != 0,
            include_prerelease: mode & 2 != 0,
        };
        let result = match kind {
            "subset" => {
                subsets += 1;
                subset_with(a, b, options)
                    .ok()
                    .map(|value| value.to_string())
            }
            "validRange" => {
                ranges += 1;
                valid_range_with(a, options)
            }
            _ => return Err(io::Error::other("Unknown comparison kind")),
        };
        let actual = result.as_deref().unwrap_or("invalid");
        if actual != expected {
            mismatches += 1;
            if mismatches <= 10 {
                eprintln!(
                    "{kind}({a:?}, {b:?}, {options:?}) expected {expected:?}, got {actual:?}"
                );
            }
        }
    }
    println!("{subsets} subset cases, {ranges} validRange cases, {mismatches} mismatches");
    if (subsets, ranges) != (28_800, 44_544) {
        return Err(io::Error::other("Incomplete comparison matrix"));
    }
    Ok(if mismatches == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
