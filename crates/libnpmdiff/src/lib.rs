//! Local directory and tarball cases from npm/cli workspaces/libnpmdiff.
mod format_diff;
mod untar;
use std::path::Path;

pub struct Options {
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
    let [a, b] = specs else {
        return Err("EDIFFARGS: libnpmdiff needs two arguments to compare".into());
    };
    let before = untar::read(a, where_, &opts.files)?;
    let after = untar::read(b, where_, &opts.files)?;
    Ok(format_diff::format(&before, &after, opts))
}
