//! npm/cli lib/base-cmd.js validateCli. Validate after command flags have
//! consumed their own options, before any command side effects.
pub mod flags;
use modpkg_config::{Config, Origin, Source, Unknown};

// npm.load warns once for the effective value, before validating the
// selected command. An explicit --no-force overrides inherited settings.
pub fn warn_force(config: &Config) {
    if config.get("force") == Some("true")
        && !matches!(config.get("loglevel"), Some("silent" | "error"))
    {
        use std::io::IsTerminal;
        let prefix = modpkg_cli::display::log_prefix(
            "mod",
            "warn",
            "using --force",
            config.color_for_tty(std::io::stderr().is_terminal()),
        );
        eprintln!("{prefix} Recommended protections disabled.");
    }
}

fn display(u: &Unknown, cli: bool) -> String {
    let name = u.base_key.as_ref().unwrap_or(&u.key);
    // A malformed scope can contain a URL with userinfo. Only echo
    // ordinary config names and credential-free scope prefixes.
    let safe = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    let name = if safe(name) { name } else { "[redacted]" };
    let mut label = if cli {
        format!("--{name}")
    } else {
        format!("{name:?}")
    };
    if let Some((scope, _)) = u.key.rsplit_once(':')
        && name != "[redacted]"
        && (scope.strip_prefix('@').is_some_and(safe)
            || scope
                .strip_prefix("//")
                .is_some_and(|path| path.split('/').all(|part| part.is_empty() || safe(part))))
    {
        label.push_str(&format!(" ({})", u.key));
    }
    label
}

pub struct ConfigError {
    pub message: String,
    pub unknown_configs: Vec<(Origin, String)>,
}

impl From<ConfigError> for String {
    fn from(error: ConfigError) -> Self {
        error.message
    }
}

impl std::fmt::Debug for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigError")
            .field("message", &self.message)
            .field("count", &self.unknown_configs.len())
            .finish()
    }
}

// npm loads executable extension settings only from the project or CLI.
// Validate provenance before consulting any path, without reading the file.
pub fn validate_extension_source(cfg: &Config) -> Result<(), ConfigError> {
    let source = match cfg.source("extension-file") {
        Some(Source::Environment) => "env",
        Some(Source::Builtin) => "builtin",
        Some(Source::Global) => "global",
        Some(Source::User) => "user",
        Some(Source::Default | Source::Project | Source::Cli) | None => return Ok(()),
    };
    Err(ConfigError {
        message: format!(
            "ENPMEXTENSIONCONFIG: `extension-file` may only be set in project config or on the command line, not from {source} config"
        ),
        unknown_configs: Vec::new(),
    })
}

pub fn validate_cli(
    cfg: &Config,
    unknown: &[&str],
    mut warn: impl FnMut(String),
) -> Result<(), ConfigError> {
    validate_extension_source(cfg)?;
    let mut unknown_configs = vec![];
    let mut diagnostics = cfg.diagnostics();
    let mut flags = vec![];
    for &key in unknown {
        diagnostics.check_unknown(Origin::Config(Source::Cli), key);
    }
    for item in diagnostics.unknown(Some(Origin::Config(Source::Cli))) {
        if unknown.contains(&item.key.as_str()) {
            unknown_configs.push((item.origin, item.key.clone()));
            flags.push(format!("  - {}", display(item, true)));
        }
    }
    let strict = cfg.get("strict-npmrc") == Some("true");
    let quiet = matches!(cfg.get("loglevel"), Some("silent" | "error"));
    let mut files = vec![];
    for (source, location) in [
        (Source::Builtin, "builtin"),
        (Source::Project, "project"),
        (Source::User, "user"),
        (Source::Global, "global"),
    ] {
        for item in diagnostics.unknown(Some(Origin::Config(source))) {
            let label = display(item, false);
            if strict {
                let file = cfg
                    .path(source)
                    .and_then(|p| p.to_str())
                    .filter(|s| {
                        !s.chars().any(char::is_control)
                            && !s.contains("://")
                            && !cfg.interpolated("userconfig")
                            && !cfg.interpolated("globalconfig")
                    })
                    .unwrap_or("configuration file");
                unknown_configs.push((item.origin, item.key.clone()));
                files.push(format!("  - {location} config {label} from {file}"));
            } else if !quiet {
                warn(format!(
                    "Unknown {location} config {label}. This will stop working in the next major version of npm. See `npm help npmrc` for supported config options."
                ));
            }
        }
    }
    let suffix = |len| if len == 1 { "" } else { "s" };
    let mut sections = vec![];
    if !flags.is_empty() {
        sections.push(format!(
            "Unknown cli flag{}:\n{}\nRun `npm help config` for supported options.",
            suffix(flags.len()),
            flags.join("\n")
        ));
    }
    if !files.is_empty() {
        sections.push(format!("Unknown npm configuration key{}:\n{}\nSee `npm help npmrc` for supported config options.",suffix(files.len()),files.join("\n")));
    }
    if !sections.is_empty() {
        return Err(ConfigError {
            message: format!("EUNKNOWNCONFIG: {}", sections.join("\n\n")),
            unknown_configs,
        });
    }
    if !unknown.is_empty() {
        return Err(ConfigError {
            message: "EUSAGE: unsupported option".into(),
            unknown_configs,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const FILE: &str = "bogus-user-key=yes\n@scope:bogus-scoped=no";
    fn config(file: &str, options: &[(&str, &str)]) -> Config {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user.npmrc");
        std::fs::write(&user, file).unwrap();
        let mut args = std::collections::BTreeMap::from([(
            "userconfig".into(),
            user.to_string_lossy().into_owned(),
        )]);
        for &(key, value) in options {
            args.insert(key.into(), value.into());
        }
        Config::load_from(
            root.path(),
            &std::collections::BTreeMap::from([("npm_config_bogus_env".into(), "yes".into())]),
            &args,
            None,
        )
        .unwrap()
    }

    #[test]
    fn warn_file_keys() {
        let mut warnings = vec![];
        validate_cli(&config(FILE, &[]), &[], |msg| warnings.push(msg)).unwrap();
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("bogus-user-key") && warnings[0].contains("npm help npmrc"));
        assert!(warnings[1].contains("bogus-scoped"));
    }
    #[test]
    fn suppressed() {
        validate_cli(&config(FILE, &[("loglevel", "error")]), &[], |_| panic!()).unwrap();
    }
    #[test]
    fn strict() {
        let err = validate_cli(
            &config(FILE, &[("strict-npmrc", "true")]),
            &[],
            |_| panic!(),
        )
        .unwrap_err();
        assert!(
            err.message
                .starts_with("EUNKNOWNCONFIG: Unknown npm configuration keys:")
        );
        assert!(
            err.message.find("bogus-user-key").unwrap() < err.message.find("bogus-scoped").unwrap()
        );
        assert!(err.message.contains("npm help npmrc"));
    }
    #[test]
    fn combined() {
        let cfg = config("bogus-user-key=yes\nstrict-npmrc=true", &[]);
        let err = validate_cli(&cfg, &["unknown-cli"], |_| panic!()).unwrap_err();
        assert!(
            err.message
                .starts_with("EUNKNOWNCONFIG: Unknown cli flag:\n  - --unknown-cli")
        );
        assert_eq!(
            err.unknown_configs,
            vec![
                (Origin::Config(Source::Cli), "unknown-cli".to_owned()),
                (Origin::Config(Source::User), "bogus-user-key".to_owned())
            ]
        );
        assert!(
            err.message
                .contains("Unknown npm configuration key:\n  - user config \"bogus-user-key\"")
        );
    }
    #[test]
    fn separate_warnings() {
        let mut warnings = vec![];
        let err = validate_cli(&config("bogus-user-key=yes", &[]), &["unknown-cli"], |s| {
            warnings.push(s)
        })
        .unwrap_err();
        assert!(
            err.message
                .starts_with("EUNKNOWNCONFIG: Unknown cli flag:\n  - --unknown-cli")
        );
        assert_eq!(
            err.unknown_configs,
            vec![(Origin::Config(Source::Cli), "unknown-cli".to_owned())]
        );
        assert!(!err.message.contains("bogus-user-key"));
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("bogus-user-key"));
    }
    #[test]
    fn env_excluded() {
        let cfg = config("", &[]);
        validate_cli(&cfg, &[], |_| panic!()).unwrap();
        assert!(
            cfg.diagnostics()
                .unknown(Some(Origin::Config(Source::Environment)))
                .any(|item| item.key == "bogus-env")
        );
    }
    #[test]
    fn scoped() {
        let err = validate_cli(&config("", &[]), &["@scope:bogus"], |_| panic!()).unwrap_err();
        assert!(
            err.message
                .starts_with("EUNKNOWNCONFIG: Unknown cli flag:\n  - --bogus (@scope:bogus)")
        );
    }
}
