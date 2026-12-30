//! npmrc diagnostics. npm 12 collects file and CLI unknowns for deferred
//! command-specific validation. Environment and publishConfig keys only warn.
use crate::{Config, Source, valid_option};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Origin {
    Config(Source),
    PublishConfig,
}

pub struct Unknown {
    pub origin: Origin,
    pub key: String,
    pub base_key: Option<String>,
}

/// Diagnostics deliberately carries neither npmrc values nor credentials.
/// Positional arguments are retained only until the warning queue is drained.
#[derive(Default)]
pub struct Diagnostics {
    unknown: Vec<Unknown>,
    warnings: Vec<(String, String)>,
    errors: Vec<String>,
}

impl Config {
    pub fn diagnostics(&self) -> Diagnostics {
        self.diagnostics_with(valid_option)
    }

    /// Inspect unknowns against an embedder's supported option names.
    /// This is advisory and does not change parsing or authentication checks.
    pub fn diagnostics_with(&self, defined: impl Fn(&str) -> bool) -> Diagnostics {
        let mut out = Diagnostics::default();
        for (&source, layer) in &self.layers {
            if source == Source::Default {
                continue;
            }
            // Unknown npmrc keys are reported in declaration order.
            let ordered = self.file_key_order.get(&source);
            let keys = ordered
                .into_iter()
                .flatten()
                .filter(|key| layer.contains_key(*key))
                .chain(layer.keys().filter(|_| ordered.is_none()));
            for key in keys {
                if matches!(
                    key.as_str(),
                    "maxsockets" | "fetch-retries" | "fetch-timeout" | "depth" | "searchlimit"
                ) && layer[key]
                    .iter()
                    .any(|v| v != "null" && crate::typed_field::number(v).is_none())
                {
                    out.errors
                        .push(format!("invalid config {key}: must be a numeric value"));
                }
                if !self.interpolated(key) {
                    out.check_unknown_with(Origin::Config(source), key, &defined);
                }
            }
        }
        if self.invalid_project_prefix
            && let Some(project) = self.path(Source::Project)
        {
            out.errors.push(format!(
                "prefix cannot be changed from project config: {}",
                project.display()
            ));
        }
        out
    }
}

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js coerces
// numeric fields before invalid-config diagnostics run.
#[test]
fn diagnostics_accept_the_same_radix_values_as_typed_fields() {
    let mut cfg = Config::default();
    let layer = crate::Layer::from([
        ("searchlimit".into(), vec!["0x10".into()]),
        ("depth".into(), vec!["0b11".into()]),
        ("fetch-retries".into(), vec!["0o3".into()]),
        ("fetch-timeout".into(), vec!["0x+1".into()]),
    ]);
    cfg.insert_layer(Source::Cli, layer).unwrap();
    let diagnostics = cfg.diagnostics();
    let expected = "invalid config fetch-timeout: must be a numeric value";
    assert_eq!(diagnostics.errors(), [expected]);
}

impl Diagnostics {
    pub fn check_unknown(&mut self, origin: Origin, key: &str) {
        self.check_unknown_with(origin, key, valid_option);
    }

    fn check_unknown_with(&mut self, origin: Origin, key: &str, defined: impl Fn(&str) -> bool) {
        if defined(key) || matches!(key, "npm-version" | "global-prefix" | "local-prefix") {
            return;
        }
        let base = key.rsplit_once(':').map(|(_, name)| name);
        if let Some(field) = base
            && (defined(field)
                || matches!(
                    field,
                    "_authToken" | "_password" | "certfile" | "email" | "keyfile" | "username"
                ))
        {
            return;
        }
        self.unknown.push(Unknown {
            origin,
            key: key.to_owned(),
            base_key: base.map(str::to_owned),
        });
        let location = match origin {
            Origin::PublishConfig => "publishConfig",
            Origin::Config(Source::Environment) => "env",
            _ => return,
        };
        let name = base.unwrap_or(key);
        // Do not include an unvalidated registry URL or scoped prefix.
        let notice = if origin == Origin::PublishConfig {
            " This will stop working in the next major version of npm."
        } else {
            ""
        };
        self.queue_warning(
            name,
            &format!(
                "Unknown {location} config {name:?}.{notice} See `npm help npmrc` for supported config options."
            ),
        );
    }

    pub fn unknown(&self, source: Option<Origin>) -> impl Iterator<Item = &Unknown> {
        self.unknown.iter().filter(move |u| match source {
            Some(s) => u.origin == s,
            None => !matches!(
                u.origin,
                Origin::PublishConfig | Origin::Config(Source::Environment)
            ),
        })
    }

    pub fn valid(&self) -> bool {
        self.errors.is_empty()
    }
    pub fn errors(&self) -> &[String] {
        &self.errors
    }
    pub fn queue_warning(&mut self, key: &str, message: &str) {
        self.warnings.push((key.into(), message.into()))
    }
    pub fn remove_warning(&mut self, key: &str) {
        self.warnings.retain(|(k, _)| k != key);
    }
    pub fn take_warnings(&mut self) -> Vec<String> {
        self.warnings.drain(..).map(|(_, msg)| msg).collect()
    }
    /// Call only for a positional value that is safe to display.
    pub fn unknown_flag(&mut self, key: &str, next: Option<&str>) {
        self.check_unknown(Origin::Config(Source::Cli), key);
        if let Some(value) = next.filter(|value| !value.is_empty()) {
            self.queue_warning(
                &format!("unknown:{value}"),
                &format!("{value:?} is being parsed as a normal command line argument."),
            );
        }
    }
    pub fn unknown_positionals(&self) -> impl Iterator<Item = &str> {
        self.warnings
            .iter()
            .filter_map(|(key, _)| key.strip_prefix("unknown:"))
    }
    pub fn remove_unknown_positional(&mut self, value: &str) {
        self.remove_warning(&format!("unknown:{value}"));
    }
}

// npm/cli 7acc3775 workspaces/config/lib/index.js unknownHandler
// queues positional warnings only for truthy next arguments.
#[test]
fn empty_positionals_do_not_enqueue_or_remove_unknown_flags() {
    let mut warnings = Diagnostics::default();
    for next in [None, Some(""), Some("0"), Some(" "), Some("0")] {
        warnings.unknown_flag("unrecognized-example", next);
    }
    let args = warnings.unknown_positionals().collect::<Vec<_>>();
    assert_eq!(args, ["0", " ", "0"]);
    warnings.remove_unknown_positional("0");
    assert_eq!(warnings.unknown_positionals().collect::<Vec<_>>(), [" "]);
    assert_eq!(warnings.unknown(None).count(), 5);
    assert_eq!(warnings.take_warnings().len(), 1);
    assert!(warnings.take_warnings().is_empty());
}

// @npmcli/config loadCLI and nopt's resolveShort. Leave unknown names for
// command-specific validation. Never include the value in diagnostics.
const LONG_SHORTHANDS: &[&str] = &[
    "enjoy-by",
    "dd",
    "ddd",
    "quiet",
    "silent",
    "verbose",
    "desc",
    "help",
    "local",
    "no",
    "porcelain",
    "readonly",
    "reg",
    "iwr",
    "ws",
];

fn single_option(ch: char) -> Option<&'static str> {
    Some(match ch {
        'd' => "--loglevel=info",
        'q' => "--loglevel=warn",
        's' => "--loglevel=silent",
        'n' => "--no-yes",
        'a' => "--all",
        'c' => "--call",
        'f' => "--force",
        'g' => "--global",
        'L' => "--location",
        'l' => "--long",
        'm' => "--message",
        'p' => "--parseable",
        'C' => "--prefix",
        'S' => "--save",
        'B' => "--save-bundle",
        'D' => "--save-dev",
        'E' => "--save-exact",
        'O' => "--save-optional",
        'P' => "--save-prod",
        '?' | 'H' | 'h' => "--usage",
        'v' => "--version",
        'w' => "--workspace",
        'y' => "--yes",
        _ => return None,
    })
}

/// nopt checks exact definitions and shorthands before grouped flags.
/// Keep an attached value on the final option, e.g. -sw=app.
pub fn expand_cli_group(arg: &str) -> Option<Vec<String>> {
    let key = arg.strip_prefix('-')?.trim_start_matches('-');
    let (key, suffix) = key.split_at(key.find('=').unwrap_or(key.len()));
    if key.len() < 2
        || !key.chars().all(|ch| single_option(ch).is_some())
        || LONG_SHORTHANDS.contains(&key)
        || crate::save::DEFINITIONS
            .iter()
            .any(|&(name, _)| key == name)
    {
        return None;
    }
    let mut flags: Vec<_> = key
        .chars()
        .filter_map(single_option)
        .map(String::from)
        .collect();
    flags.last_mut()?.push_str(suffix);
    Some(flags)
}

pub fn normalize_cli_flag(arg: &mut String) -> Result<(), String> {
    if !arg.starts_with('-') || arg == "--" {
        return Ok(());
    }
    if let Some(short) = arg.strip_prefix('-')
        && LONG_SHORTHANDS.contains(&short)
    {
        return Err(format!(
            "EUNKNOWNCONFIG: -{short} is not a valid single-hyphen cli flag. Did you mean --{short}?"
        ));
    }
    let option = arg.split('=').next().unwrap_or_default();
    let key = option.trim_start_matches('-');
    if key.is_empty()
        || crate::save::DEFINITIONS
            .iter()
            .any(|&(name, _)| key == name)
    {
        return Ok(());
    }
    if LONG_SHORTHANDS.contains(&key) {
        let expanded = match key {
            "desc" => "--description",
            "ws" => "--workspaces",
            "iwr" => "--include-workspace-root",
            "reg" => "--registry",
            "porcelain" => "--parseable",
            "enjoy-by" => "--before",
            _ => return Ok(()),
        };
        arg.replace_range(..option.len(), expanded);
        return Ok(());
    }
    // nopt accepts combinations of single-character aliases such as -glp.
    if key.chars().all(|ch| single_option(ch).is_some()) {
        return Ok(());
    }
    let name = key.trim_start_matches("no-");
    let mut options = crate::save::DEFINITIONS
        .iter()
        .map(|&(k, _)| k)
        .filter(|k| k.starts_with(name));
    let mut short = LONG_SHORTHANDS
        .iter()
        .copied()
        .filter(|k| k.starts_with(key));
    let suggestion = match (options.next(), options.next()) {
        (Some(long), None) if long != name => Some((name, long)),
        _ => match (short.next(), short.next()) {
            (Some(long), None) => Some((key, long)),
            _ => None,
        },
    };
    if let Some((short, long)) = suggestion {
        return Err(format!(
            "EUNKNOWNCONFIG: Invalid abbreviated flag \"--{short}\". Did you mean \"--{long}\"?"
        ));
    }
    Ok(())
}
