//! Compare the tab-separated synthetic vectors emitted by semver-diff.cjs.
use modpkg_node_semver::{Options, coerce_with, min_version_with, subset_with, valid_range_with};
use std::{
    io::{self, BufRead},
    process::ExitCode,
};

fn main() -> io::Result<ExitCode> {
    let mut minimums = 0;
    let mut coercions = [0, 0];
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
            "coerce" => {
                let rtl = match b {
                    "ltr" => false,
                    "rtl" => true,
                    _ => return Err(io::Error::other("Invalid coerce direction")),
                };
                coercions[usize::from(rtl)] += 1;
                coerce_with(a, options, rtl).map(|v| format!("{v}+{}", v.build.join(".")))
            }
            "minVersion" => {
                minimums += 1;
                min_version_with(a, options)
                    .ok()
                    .map(|minimum| match minimum {
                        Some(v) => format!(
                            "{v}|{}|{}|{}",
                            v.build.join("."),
                            u8::from(v.options.loose),
                            u8::from(v.options.include_prerelease)
                        ),
                        None => "none".into(),
                    })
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
    println!(
        "{} forward and {} RTL coerce cases",
        coercions[0], coercions[1]
    );
    println!("{minimums} minVersion cases");
    println!("{subsets} subset cases, {ranges} validRange cases, {mismatches} mismatches");
    if (subsets, ranges, coercions, minimums) != (28_800, 44_544, [512, 320], 960) {
        return Err(io::Error::other("Incomplete comparison matrix"));
    }
    Ok(if mismatches == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
