//! npm/cli workspaces/arborist/lib/release-age-exclude.js.
use globset::GlobBuilder;
use modpkg_npm_package_arg::{Kind, PackageSpec};

pub(super) fn trusted_spec(spec: &PackageSpec) -> &PackageSpec {
    if spec.kind == Kind::Alias
        && let Some(target) = spec.sub_spec.as_deref()
        && target.registry == Some(true)
    {
        return target;
    }
    spec
}

pub(super) fn excluded(name: Option<&str>, patterns: &[&str]) -> Result<bool, String> {
    let Some(name) = name.filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    for &pattern in patterns {
        if name == pattern {
            return Ok(true);
        }
        // A non-matching literal package name needs no glob compilation.
        if !pattern.contains(['*', '?', '[', '{', '}', '\\']) {
            continue;
        }
        // Minimatch preserves braces without a list or sequence. Do not
        // let a one-arm group exempt a different, unbraced package name.
        let literal;
        let pattern = if pattern.contains(['{', '}'])
            && !pattern.contains([',', '[', ']', '\\'])
            && !pattern.contains("..")
        {
            literal = pattern.replace('{', "[{]").replace('}', "[}]");
            literal.as_str()
        } else {
            pattern
        };
        // Leading ! and # are literals. A wildcard must not span a scope slash.
        let matcher = GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .map_err(|_| "invalid min-release-age-exclude pattern")?
            .compile_matcher();
        if matcher.is_match(name) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use modpkg_npm_package_arg::resolve;
    use std::path::Path;

    #[test]
    fn no_patterns() {
        assert!(!excluded(Some("lodash"), &[]).unwrap());
        let cfg = modpkg_config::Config::default();
        assert!(!excluded(Some("lodash"), &cfg.min_release_age_exclude()).unwrap());
    }

    #[test]
    fn no_name() {
        for name in [None, Some("")] {
            assert!(!excluded(name, &["*"]).unwrap());
        }
    }

    #[test]
    fn exact_names() {
        assert!(excluded(Some("lodash"), &["lodash"]).unwrap());
        assert!(excluded(Some("@myorg/utils"), &["@myorg/utils"]).unwrap());
        let names = ["lodash", "react", "vue"];
        assert!(excluded(Some("react"), &names).unwrap());
        assert!(!excluded(Some("react-dom"), &["react"]).unwrap());
    }

    #[test]
    fn globs() {
        let scope = ["@myorg/*"];
        assert!(excluded(Some("@myorg/utils"), &scope).unwrap());
        assert!(excluded(Some("@myorg/shared-utils"), &scope).unwrap());
        assert!(!excluded(Some("@other/utils"), &scope).unwrap());
        assert!(!excluded(Some("@myorg/utils"), &["*"]).unwrap());
        assert!(excluded(Some("lodash"), &["lo*"]).unwrap());
        assert!(!excluded(Some("react"), &["@myorg/*", "lodash"]).unwrap());
    }

    // npm/cli 7acc3775 workspaces/arborist/test/release-age-exclude.js
    // "matches glob patterns", with literal braces and noext enabled.
    #[test]
    fn non_expanding_braces_do_not_exempt_unbraced_names() {
        for pattern in ["{core}", "c{or}e", "co{}re", "{cor*}", "core{"] {
            assert!(!excluded(Some("core"), &[pattern]).unwrap(), "{pattern}");
        }
        let name = Some("@demo/core");
        assert!(!excluded(name, &["@demo/{core}"]).unwrap());
        assert!(!excluded(name, &["@demo/+(core|ui)"]).unwrap());
        assert!(excluded(name, &["other", "@demo/{core,ui}"]).unwrap());
        assert!(excluded(name, &["other", "@demo/core"]).unwrap());
    }

    #[test]
    fn literal_prefixes() {
        assert!(!excluded(Some("lodash"), &["!react"]).unwrap());
        assert!(!excluded(Some("react"), &["!react"]).unwrap());
        assert!(!excluded(Some("lodash"), &["#lodash"]).unwrap());
    }

    #[test]
    fn trusted_name() {
        fn name(spec: Option<&PackageSpec>) -> Option<&str> {
            spec.map(trusted_spec)?.name.as_deref()
        }
        assert_eq!(name(None), None);
        for (key, raw, expected) in [
            ("lodash", "^4.17.0", "lodash"),
            ("@scope/pkg", "^1.0.0", "@scope/pkg"),
            ("@myorg/x", "npm:attacker-pkg@1.0.0", "attacker-pkg"),
        ] {
            let spec = resolve(Some(key), raw, Path::new(".")).unwrap();
            assert_eq!(name(Some(&spec)), Some(expected));
        }
    }

    #[test]
    fn alias_exclusion() {
        let raw = "npm:attacker-pkg@1.0.0";
        let spec = resolve(Some("@myorg/x"), raw, Path::new(".")).unwrap();
        let patterns = ["@myorg/*"];
        assert!(excluded(spec.name.as_deref(), &patterns).unwrap());
        let target = trusted_spec(&spec);
        assert!(!excluded(target.name.as_deref(), &patterns).unwrap());
    }
}
