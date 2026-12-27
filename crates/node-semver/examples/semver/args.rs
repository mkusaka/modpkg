//! Port of bin/semver.js. Help text identifies the pinned upstream release.
use modpkg_node_semver::{Options, SemVer, coerce_with, inc_with, satisfies_with};
use std::collections::VecDeque;
pub fn run(argv: &[&str]) -> (u8, String, String) {
    let mut args = VecDeque::from(argv.to_vec());
    let help = || (0, include_str!("help.txt").into(), String::new());
    if args.is_empty() {
        return help();
    }
    let mut versions = Vec::new();
    let mut ranges = Vec::new();
    let (mut coerce, mut rtl, mut reverse) = (false, false, false);
    let mut options = Options::default();
    let mut increment = None;
    let mut identifier = "";
    let mut base = Some(false);
    while let Some(mut arg) = args.pop_front() {
        if let Some((key, value)) = arg.split_once('=') {
            arg = key;
            args.push_front(value);
        }
        match arg {
            "-rv" | "-rev" | "--rev" | "--reverse" => reverse = true,
            "-l" | "--loose" => options.loose = true,
            "-p" | "--include-prerelease" => options.include_prerelease = true,
            "-v" | "--version" => versions.extend(args.pop_front()),
            "-i" | "--inc" | "--increment" => {
                increment = Some(match args.front().copied() {
                    Some(
                        "major" | "minor" | "patch" | "premajor" | "preminor" | "prepatch"
                        | "prerelease" | "release",
                    ) => (args.pop_front().unwrap(), None, arg),
                    next => ("patch", next, arg),
                });
            }
            "--preid" => identifier = args.pop_front().unwrap_or_default(),
            "-r" | "--range" => ranges.push(args.pop_front().unwrap_or_default()),
            "-n" => {
                base = match args.pop_front() {
                    Some("false") => None,
                    n => Some(n == Some("1")),
                }
            }
            "-c" | "--coerce" => coerce = true,
            "--rtl" => rtl = true,
            "--ltr" => rtl = false,
            "-h" | "--help" | "-?" => return help(),
            _ => versions.push(arg),
        }
    }
    let mut err = String::new();
    if let Some((_, Some(value), flag)) = increment
        && versions.contains(&value)
        && SemVer::parse_with(value, options).is_err()
    {
        err = format!(
            "Invalid value for {flag}; defaulting to 'patch'. This may become a failure in future major versions.\n"
        );
    }
    let mut valid: Vec<_> = versions
        .into_iter()
        .filter_map(|v| {
            if coerce && let Some(c) = coerce_with(v, options, rtl) {
                return Some(c);
            }
            SemVer::parse_with(v, options).ok()
        })
        .collect();
    if increment.is_some() && !valid.is_empty() && (valid.len() != 1 || !ranges.is_empty()) {
        err.push_str("--inc can only be used on a single version with no range\n");
        return (1, String::new(), err);
    }
    valid.retain(|v| {
        ranges
            .iter()
            .all(|r| satisfies_with(&v.to_string(), r, options))
    });
    valid.sort_by(|a, b| if reverse { b.cmp(a) } else { a.cmp(b) });
    let mut out = String::new();
    for version in valid {
        let mut text = version.to_string();
        if let Some((release, _, _)) = increment {
            text = inc_with(&text, release, options, identifier, base)
                .unwrap_or_else(|| "null".into());
        }
        out.push_str(&text);
        out.push('\n');
    }
    (u8::from(out.is_empty()), out, err)
}
