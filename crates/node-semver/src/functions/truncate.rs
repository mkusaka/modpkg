use super::{VersionInput, parse};
pub fn truncate<'a>(s: impl Into<VersionInput<'a>>, release: &str) -> Option<String> {
    let mut v = parse(s)?.into_owned();
    match release {
        "major" => {
            v.minor = 0;
            v.patch = 0;
        }
        "minor" => v.patch = 0,
        "patch" => {}
        "premajor" | "preminor" | "prepatch" | "prerelease" => return Some(v.to_string()),
        _ => return None,
    }
    v.prerelease.clear();
    Some(v.to_string())
}
