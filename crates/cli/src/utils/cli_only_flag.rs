//! npm/cli lib/utils/cli-only-flag.js
use modpkg_config::{Config, Source};

fn value(source: Option<Source>, resolved: Option<&str>) -> Option<&str> {
    resolved.filter(|_| source == Some(Source::Cli))
}

pub fn cli_only_flag<'a>(cfg: &'a Config, key: &str) -> Option<&'a str> {
    value(cfg.source(key), cfg.get(key))
}

pub struct PatchRelaxOpts {
    pub allow_unused_patches: Option<bool>,
    pub ignore_patch_failures: Option<bool>,
}

pub fn patch_relax_opts(cfg: &Config) -> PatchRelaxOpts {
    let flag = |key| cli_only_flag(cfg, key).and_then(|s| s.parse().ok());
    PatchRelaxOpts {
        allow_unused_patches: flag("allow-unused-patches"),
        ignore_patch_failures: flag("ignore-patch-failures"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_cli() {
        for flag in ["true", "false"] {
            assert_eq!(value(Some(Source::Cli), Some(flag)), Some(flag));
        }
    }

    #[test]
    fn inherited_values() {
        for source in [
            Source::Environment,
            Source::Project,
            Source::User,
            Source::Global,
            Source::Builtin,
            Source::Default,
        ] {
            assert_eq!(value(Some(source), Some("true")), None);
        }
        assert_eq!(value(None, Some("true")), None);
    }

    #[test]
    fn patch_options() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        std::fs::write(dir.path().join(".npmrc"), "ignore-patch-failures=true\n").unwrap();
        let cli = [("allow-unused-patches".into(), "true".into())].into();
        let home = dir.path().join("home").display().to_string();
        let env = [("HOME".into(), home)].into();
        let cfg = Config::load_from(dir.path(), &env, &cli, None).unwrap();
        assert_eq!(cfg.source("ignore-patch-failures"), Some(Source::Project));
        let opts = patch_relax_opts(&cfg);
        assert_eq!(opts.allow_unused_patches, Some(true));
        assert_eq!(opts.ignore_patch_failures, None);
    }
}
