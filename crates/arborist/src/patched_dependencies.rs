//! Selector precedence from lib/patched-dependencies.js.
use modpkg_node_semver::{compare, satisfies, subset, valid};

pub fn parse_selector(key: &str) -> (&str, Option<&str>) {
    if let Some((n, _)) = key.match_indices('@').find(|(n, _)| *n != 0) {
        (&key[..n], Some(&key[n + 1..]))
    } else {
        (key, None)
    }
}

pub fn match_selector<'a>(
    keys: impl Iterator<Item = &'a str>,
    name: &str,
    version: &str,
) -> Result<Option<&'a str>, Vec<&'a str>> {
    let mut fallback = None;
    let mut ranges = vec![];
    for key in keys {
        let (target, spec) = parse_selector(key);
        if target != name {
            continue;
        }
        match spec {
            None => fallback = Some(key),
            Some(s) if valid(s).is_some() => {
                if compare(s, version).is_ok_and(|c| c.is_eq()) {
                    return Ok(Some(key));
                }
            }
            Some(s) if satisfies(version, s) => ranges.push((key, s)),
            _ => {}
        }
    }
    let Some(mut best) = ranges.first().copied() else {
        return Ok(fallback);
    };
    for &(key, spec) in &ranges[1..] {
        if subset(spec, best.1) == Ok(true) {
            best = (key, spec);
        } else if subset(best.1, spec) != Ok(true) {
            return Err(ranges.iter().map(|x| x.0).collect());
        }
    }
    Ok(Some(best.0))
}
#[test]
fn exact_then_subset_then_name() {
    let keys = ["@scope/x", "@scope/x@^1", "@scope/x@~1.2", "@scope/x@1.2.3"];
    for (i, v) in ["2.0.0", "1.1.1", "1.2.4", "1.2.3"].iter().enumerate() {
        assert_eq!(
            match_selector(keys.into_iter(), "@scope/x", v),
            Ok(Some(keys[i]))
        );
    }
    assert!(match_selector(["x@>=1", "x@<3"].into_iter(), "x", "2.1.0").is_err());
}
