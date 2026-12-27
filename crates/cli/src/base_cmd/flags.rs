//! String-valued command definitions from BaseCommand.flags. Leave global
//! arguments for Config and preserve repeated list options for the caller.
use modpkg_config::Diagnostics;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Definition {
    pub key: &'static str,
    pub aliases: &'static [&'static str],
    pub short: &'static [&'static str],
    pub default: Option<&'static str>,
    /// Config-backed scalar options use the last supplied value. Provider
    /// flags reject duplicate values by default.
    pub last_wins: bool,
}

pub struct Parsed {
    pub values: BTreeMap<&'static str, Option<String>>,
    pub rest: Vec<String>,
}

pub fn parse(defs: &[Definition], argv: &[String]) -> Result<Parsed, String> {
    let mut rest = Vec::new();
    let mut raw = BTreeMap::new();
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            rest.push(arg.clone());
            rest.extend(iter.cloned());
            break;
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        let name = if let Some(long) = flag.strip_prefix("--") {
            defs.iter().find_map(|d| {
                std::iter::once(d.key)
                    .chain(d.aliases.iter().copied())
                    .find(|k| *k == long)
            })
        } else {
            flag.strip_prefix('-').and_then(|short| {
                defs.iter()
                    .find(|d| d.short.contains(&short))
                    .map(|d| d.key)
            })
        };
        let Some(name) = name else {
            rest.push(arg.clone());
            continue;
        };
        let value = inline
            .or_else(|| iter.next().map(String::as_str))
            .filter(|s| {
                !s.trim().is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control)
            })
            .ok_or_else(|| format!("EUSAGE: missing --{name} value"))?;
        if raw.insert(name, value.to_owned()).is_some()
            && !defs.iter().any(|def| def.key == name && def.last_wins)
        {
            return Err(format!("EUSAGE: duplicate --{name} option"));
        }
    }
    let mut values = BTreeMap::new();
    for def in defs {
        let provided: Vec<_> = std::iter::once(def.key)
            .chain(def.aliases.iter().copied())
            .filter(|k| raw.contains_key(k))
            .collect();
        if provided.len() > 1 {
            return Err(format!(
                "Please provide only one of --{}",
                provided.join(" or --")
            ));
        }
        let value = provided
            .first()
            .and_then(|k| raw.remove(k))
            .or_else(|| def.default.map(str::to_owned));
        values.insert(def.key, value);
    }
    Ok(Parsed { values, rest })
}

pub fn positionals(
    args: &[String],
    expected: Option<usize>,
    diagnostics: &mut Diagnostics,
) -> Result<(), String> {
    let consumed: Vec<_> = diagnostics
        .unknown_positionals()
        .filter(|arg| !args.iter().any(|s| s == arg))
        .map(str::to_owned)
        .collect();
    for key in consumed {
        diagnostics.remove_unknown_positional(&key);
    }
    if let Some(max) = expected
        && args.len() > max
    {
        let extra = &args[max..];
        return Err(format!(
            "EUSAGE: Unknown positional argument{}: {}",
            if extra.len() == 1 { "" } else { "s" },
            extra.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }
    fn mountain() -> Definition {
        Definition {
            key: "mountain",
            default: Some("everest"),
            aliases: &["peak", "summit"],
            short: &["m", "M"],
            last_wins: false,
        }
    }
    fn id() -> Definition {
        Definition {
            key: "id",
            ..Default::default()
        }
    }
    #[test]
    fn definitions() {
        for (s, expect) in [
            ("--mountain=kilimanjaro", "kilimanjaro"),
            ("", "everest"),
            ("--mountain=denali --bug", "denali"),
            ("--peak=denali", "denali"),
            ("--summit=denali", "denali"),
            ("-m denali", "denali"),
            ("-M denali", "denali"),
        ] {
            let result = parse(&[mountain()], &args(s)).unwrap();
            assert_eq!(
                result.values,
                BTreeMap::from([("mountain", Some(expect.into()))])
            );
            if s.is_empty() {
                assert!(result.rest.is_empty());
            }
        }
        assert!(parse(&[], &[]).unwrap().values.is_empty());
    }
    #[test]
    fn aliases_conflict() {
        for s in [
            "--mountain=everest --peak=denali",
            "--peak=denali --mountain=everest",
        ] {
            let err = parse(&[mountain()], &args(s)).err().unwrap();
            assert_eq!(err, "Please provide only one of --mountain or --peak");
        }
    }
    #[test]
    fn consumed_warnings() {
        for tail in ["", "def456"] {
            let mut d = Diagnostics::default();
            d.unknown_flag("id", Some("abc123"));
            let result = parse(&[id()], &args(&format!("--id abc123 {tail}"))).unwrap();
            assert_eq!(result.values["id"].as_deref(), Some("abc123"));
            assert_eq!(result.rest, args(tail));
            positionals(&result.rest, None, &mut d).unwrap();
            assert!(d.take_warnings().is_empty());
        }
        let mut d = Diagnostics::default();
        d.queue_warning(
            "unknown:truepositional",
            "truepositional was parsed as positional",
        );
        let result = parse(&[id()], &args("truepositional")).unwrap();
        positionals(&result.rest, None, &mut d).unwrap();
        assert_eq!(result.rest, ["truepositional"]);
        assert_eq!(result.values["id"], None);
        assert_eq!(
            d.take_warnings(),
            ["truepositional was parsed as positional"]
        );
    }
    #[test]
    fn positional_limits() {
        let mut d = Diagnostics::default();
        let many = args("pkg1 extra1 extra2");
        let result = parse(&[id()], &many).unwrap();
        positionals(&result.rest, None, &mut d).unwrap();
        assert_eq!(result.rest, many);
        assert_eq!(result.values["id"], None);
        assert_eq!(
            positionals(&many, Some(1), &mut d).unwrap_err(),
            "EUSAGE: Unknown positional arguments: extra1, extra2"
        );
        assert_eq!(
            positionals(&many[..2], Some(1), &mut d).unwrap_err(),
            "EUSAGE: Unknown positional argument: extra1"
        );
    }
}
