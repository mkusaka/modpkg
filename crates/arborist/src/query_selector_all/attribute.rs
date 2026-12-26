use super::parser::{split, unquote};
use crate::Error;
use modpkg_node_semver as semver;
use serde_json::Value;

fn test(val: &Value, op: &str, expected: &str, insensitive: bool) -> bool {
    if op.is_empty() {
        return !val.is_null() && val != false && val != 0 && val != "";
    }
    if let Some(items) = val.as_array() {
        return items
            .iter()
            .any(|item| test(item, op, expected, insensitive));
    }
    let text = match val {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return false,
    };
    let text = if insensitive {
        text.to_lowercase()
    } else {
        text
    };
    match op {
        "=" => text == expected,
        "~=" => text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| word == expected),
        "*=" => text.contains(expected),
        "|=" => text.starts_with(&format!("{expected}-")),
        "^=" => text.starts_with(expected),
        "$=" => text.ends_with(expected),
        _ => false,
    }
}

pub(super) fn attributes<'a>(pkg: &'a Value, selector: &str) -> Result<Vec<&'a Value>, Error> {
    let mut objects = vec![pkg];
    let mut matcher = selector;
    while let Some(inner) = matcher
        .strip_prefix(":attr(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let mut path = split(inner)?;
        matcher = path.pop().unwrap_or_default();
        for key in path {
            let key = unquote(key);
            let mut next = Vec::new();
            for obj in objects {
                let item = if key == "[]" { obj } else { &obj[&key] };
                if let Some(array) = item.as_array() {
                    next.extend(array);
                } else {
                    next.push(item);
                }
            }
            objects = next;
        }
    }
    let inner = matcher
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| Error::new("EQUERYATTR", selector))?
        .trim();
    let (key, op, value) = if let Some((left, right)) = inner.split_once('=') {
        let left = left.trim();
        let op = match left.as_bytes().last() {
            Some(b'~') => "~=",
            Some(b'*') => "*=",
            Some(b'|') => "|=",
            Some(b'^') => "^=",
            Some(b'$') => "$=",
            _ => "=",
        };
        (&left[..left.len() + 1 - op.len()], op, right.trim())
    } else {
        (inner, "", "")
    };
    let key = unquote(key);
    if key.is_empty() {
        return Err(Error::new("EQUERYATTR", selector));
    }
    let insensitive = value.ends_with(" i");
    let mut value = unquote(value.strip_suffix(" i").unwrap_or(value));
    if insensitive {
        value = value.to_lowercase();
    }
    Ok(objects
        .into_iter()
        .filter_map(|obj| {
            let actual = &obj[&key];
            test(actual, op, &value, insensitive).then_some(actual)
        })
        .collect())
}

pub(super) fn semver_test(pkg: &Value, args: &str) -> Result<bool, Error> {
    let parts = split(args)?;
    let query = unquote(parts[0]);
    let matcher = parts.get(1).copied().unwrap_or("[version]");
    let op = parts.get(2).copied().unwrap_or("infer");
    if semver::Range::parse(&query).is_err() {
        return Err(Error::new("EQUERYINVALIDSEMVER", query));
    }
    if !matches!(
        op,
        "infer"
            | "eq"
            | "neq"
            | "lt"
            | "lte"
            | "gt"
            | "gte"
            | "satisfies"
            | "intersects"
            | "subset"
            | "ltr"
            | "gtr"
    ) {
        return Err(Error::new("EQUERYINVALIDOPERATOR", op));
    }
    let version = semver::SemVer::parse(&query).is_ok();
    for actual in attributes(pkg, matcher)?.iter().filter_map(|v| v.as_str()) {
        let exact = semver::SemVer::parse(actual).is_ok();
        let mode = match (op, version, exact) {
            ("infer", true, true) => "eq",
            ("infer", false, false) => "intersects",
            ("infer", _, _) => "satisfies",
            _ => op,
        };
        let (a, b) = if version {
            (query.as_str(), actual)
        } else {
            (actual, query.as_str())
        };
        let matched = match mode {
            "intersects" => semver::intersects(actual, &query).unwrap_or(false),
            "subset" => semver::subset(actual, &query).unwrap_or(false),
            "satisfies" => semver::satisfies(a, b),
            "ltr" => semver::ltr(a, b).unwrap_or(false),
            "gtr" => semver::gtr(a, b).unwrap_or(false),
            _ => semver::compare(actual, &query).is_ok_and(|o| match mode {
                "eq" => o.is_eq(),
                "neq" => !o.is_eq(),
                "gt" => o.is_gt(),
                "gte" => o.is_ge(),
                "lt" => o.is_lt(),
                "lte" => o.is_le(),
                _ => false,
            }),
        };
        if matched {
            return Ok(true);
        }
    }
    Ok(false)
}
