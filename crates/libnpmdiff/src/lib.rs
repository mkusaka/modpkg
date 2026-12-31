//! Local directory, tarball and registry comparisons from npm/cli workspaces/libnpmdiff.
//!
//! # Invalid UTF-8 in file contents
//!
//! npm/cli 7acc3775 decodes both inputs as UTF-8 in libnpmdiff/lib/untar.js
//! before checking equality. Single bytes 0xfe and 0xff both become U+FFFD,
//! so npm omits that change even for a binary file with --diff-name-only.
//! This port compares the original bytes and modes first. A byte-only change
//! still produces a filename or a patch header. Text hunks use replacement
//! characters and can be empty when the decoded lines are identical.
mod archive;
mod format_diff;
mod untar;
use std::path::Path;

pub struct Options {
    pub color: bool,
    pub name_only: bool,
    pub unified: usize,
    pub ignore_space: bool,
    pub src_prefix: String,
    pub dst_prefix: String,
    pub tag_prefix: String,
    pub text: bool,
    pub files: Vec<String>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            color: false,
            name_only: false,
            unified: 3,
            ignore_space: false,
            src_prefix: "a/".into(),
            dst_prefix: "b/".into(),
            tag_prefix: "v".into(),
            text: false,
            files: vec![],
        }
    }
}

pub fn diff(specs: &[String], where_: &Path, opts: &Options) -> Result<String, String> {
    diff_with_registry(specs, where_, opts, |_, _| {
        Err("ENOTSUP: no registry transport configured".into())
    })
}

/// Manifest metadata and integrity-verified bytes provided by the caller's
/// registry transport. Direct URLs never reach this callback.
pub struct RegistryTarball {
    pub version: String,
    pub bytes: Vec<u8>,
}

pub fn diff_with_registry(
    specs: &[String],
    where_: &Path,
    opts: &Options,
    fetch: impl Fn(&str, &str) -> Result<RegistryTarball, String>,
) -> Result<String, String> {
    let [a, b] = specs else {
        return Err("EDIFFARGS: libnpmdiff needs two arguments to compare".into());
    };
    let before = untar::read_with(a, where_, &opts.files, &fetch)?;
    let after = untar::read_with(b, where_, &opts.files, &fetch)?;
    Ok(format_diff::format(&before, &after, opts))
}

#[cfg(test)]
mod tests;
