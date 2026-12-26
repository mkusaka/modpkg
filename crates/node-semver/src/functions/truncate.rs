use crate::SemVer;
pub fn truncate(s: &str, release: &str) -> Option<String> {
    let mut v = SemVer::parse(s).ok()?;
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
