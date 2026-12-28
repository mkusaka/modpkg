//! npm-normalize-package-bin v6.0.0. ISC, Copyright (c) npm, Inc.
use crate::Platform;
use serde_json::Value;
use std::path::PathBuf;

pub fn bins(pkg: &Value) -> Vec<(String, PathBuf)> {
    bins_for(pkg, Platform::native())
}

pub(crate) fn bins_for(pkg: &Value, platform: Platform) -> Vec<(String, PathBuf)> {
    modpkg_npm_normalize_package_bin::entries(pkg, platform.is_windows(), |value| {
        let mut path = PathBuf::new();
        for part in value.split(['/', '\\']) {
            match part {
                "." | "" => (),
                ".." => {
                    path.pop();
                }
                _ if part.contains(':') && platform.is_windows() => return None,
                _ => path.push(part),
            }
        }
        (!path.as_os_str().is_empty()).then_some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // npm-normalize-package-bin v6.0.0 lib/index.js normalizeObject.
    #[test]
    fn numeric_bins_are_ordered_before_and_after_basename_collisions() {
        let pkg = json!({"bin": {
            "z": "z", "dir/2": "nested", "2": "two", "10": "ten", "01": "zero",
            "0": "zero", "4294967295": "big", "4294967294": "index", "dir/__proto__": "no"
        }});
        let expected = [
            ("0", "zero"),
            ("2", "nested"),
            ("10", "ten"),
            ("4294967294", "index"),
            ("z", "z"),
            ("01", "zero"),
            ("4294967295", "big"),
        ];
        assert_eq!(
            bins(&pkg),
            expected.map(|(name, file)| (name.to_owned(), PathBuf::from(file)))
        );
    }

    #[test]
    fn array_bins_keep_the_last_target_for_each_name() {
        let pkg = json!({"bin": ["a/10", "b/2", "x/10", "a/01", "x/1", "z/0"]});
        let entries = bins(&pkg);
        let names: Vec<_> = entries.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["0", "1", "2", "10", "01"]);
        assert_eq!(entries[3].1, PathBuf::from("x").join("10"));
    }
}
