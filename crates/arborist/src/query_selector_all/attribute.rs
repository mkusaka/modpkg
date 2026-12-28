use super::parser::{split, unquote};
use crate::Error;
use modpkg_node_semver as semver;
use serde_json::Value;

pub(super) fn truthy(val: &Value) -> bool {
    !val.is_null() && val != false && val.as_f64() != Some(0.0) && val != ""
}

fn test(val: &Value, op: &str, expected: &str, insensitive: bool) -> bool {
    if op.is_empty() {
        return truthy(val);
    }
    if let Some(items) = val.as_array() {
        // npm returns Array.find's value. A matched empty string or zero
        // therefore does not select a node.
        return items
            .iter()
            .find(|item| operator(item, op, expected, insensitive))
            .is_some_and(truthy);
    }
    operator(val, op, expected, insensitive)
}

fn operator(val: &Value, op: &str, expected: &str, insensitive: bool) -> bool {
    // attributeMatch applies the empty-string fallback before comparison.
    let text = match val {
        _ if !truthy(val) => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map_or_else(
            || n.to_string(),
            |number| ryu_js::Buffer::new().format_finite(number).to_owned(),
        ),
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
            .any(|word| !word.is_empty() && word == expected),
        "*=" => text.contains(expected),
        "|=" => text.starts_with(&format!("{expected}-")),
        "^=" => text.starts_with(expected),
        "$=" => text.ends_with(expected),
        _ => false,
    }
}

// postcss-selector-parser separates the flag after a quoted string or
// unescaped whitespace. Escaped spaces are part of the compared value.
fn attribute_value(raw: &str) -> (String, bool) {
    let mut chars = raw.chars().peekable();
    let quote = chars.next_if(|ch| matches!(ch, '\'' | '"'));
    let mut value = String::new();
    while let Some(ch) = chars.next() {
        if quote == Some(ch) || quote.is_none() && ch.is_ascii_whitespace() {
            break;
        }
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        // CSS hexadecimal escapes consume at most six digits. A shorter
        // escape may consume one terminating space, including inside quotes.
        let mut code = 0;
        let mut digits = 0;
        while digits < 6 {
            let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) else {
                break;
            };
            chars.next();
            digits += 1;
            code = code * 16 + digit;
        }
        if digits == 0 {
            value.push(chars.next().unwrap_or('\\'));
        } else {
            if digits < 6 {
                chars.next_if_eq(&' ');
            }
            value.push(
                char::from_u32(code)
                    .filter(|&c| c != '\0')
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
            );
        }
    }
    let flag = chars.find(|c| !c.is_ascii_whitespace());
    let insensitive = matches!(flag, Some('i' | 'I')) && chars.all(|c| c.is_ascii_whitespace());
    (value, insensitive)
}

pub(super) fn attributes<'a>(pkg: &'a Value, selector: &str) -> Result<Vec<&'a Value>, Error> {
    attribute_values(pkg, selector, false)
}

fn attribute_values<'a>(
    pkg: &'a Value,
    selector: &str,
    semver: bool,
) -> Result<Vec<&'a Value>, Error> {
    let mut objects = vec![pkg];
    let mut looked_up = false;
    let mut matcher = selector;
    while let Some(inner) = matcher
        .strip_prefix(":attr(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let mut path = split(inner)?;
        matcher = path.pop().unwrap_or_default();
        for key in path {
            // semverPseudo returns from inside its lookup loop after the
            // first property. Ordinary :attr walks the whole path.
            if semver && looked_up {
                break;
            }
            looked_up = true;
            let key = unquote(key);
            let mut next = Vec::new();
            for obj in objects {
                let item = if key == "[]" { obj } else { &obj[&key] };
                if let Some(array) = item.as_array() {
                    next.extend(array);
                } else if truthy(item) {
                    next.push(item);
                }
            }
            objects = next;
        }
    }
    let inner = matcher
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| {
            Error::new(
                "EQUERYATTR",
                "`:attr` pseudo-class expects an attribute matcher as the last value",
            )
        })?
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
    // qualifiedAttribute keeps the raw key spelling, unlike the decoded value.
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::new(
            "EQUERYATTR",
            "`:attr` pseudo-class expects an attribute matcher as the last value",
        ));
    }
    let (mut value, insensitive) = attribute_value(value);
    if insensitive {
        value = value.to_lowercase();
    }
    Ok(objects
        .into_iter()
        .filter_map(|obj| {
            let actual = &obj[key];
            // A bare semver matcher passes the attribute directly to
            // validRange. In particular, the empty string means "*".
            ((semver && op.is_empty()) || test(actual, op, &value, insensitive)).then_some(actual)
        })
        .collect())
}

// @npmcli/query's fixupSemverSpecs allows the static operand on either
// side of the attribute. The comparison always uses the package value first.
pub(super) struct SemverFilter<'a> {
    query: &'a str,
    pub(super) matcher: &'a str,
    op: &'a str,
    version: bool,
}

impl<'a> SemverFilter<'a> {
    pub(super) fn parse(args: &'a str) -> Result<Self, Error> {
        let parts = split(args)?;
        let op = parts.get(2).copied().unwrap_or("infer");
        let op = match op.chars().next() {
            Some(ch @ ('"' | '\'')) => op
                .strip_prefix(ch)
                .and_then(|s| s.strip_suffix(ch))
                .unwrap_or(op),
            Some('[' | ':' | '.' | '#' | '*' | '>' | '~') => {
                return Err(Error::new(
                    "ESEMVERFUNC",
                    "`:semver` pseudo-class expects a function name as last value",
                ))
            }
            _ => op,
        };
        let is_static = |s: &str| !s.starts_with(['[', ':', '.', '#', '*', '"', '\'']);
        let (query, matcher) =
            match parts.as_slice() {
                [value] => (*value, "[version]"),
                [first, second, ..] if is_static(first) => (*first, *second),
                [first, second, ..] if is_static(second) => (*second, *first),
                _ => return Err(Error::new(
                    "ESEMVERVALUE",
                    "`:semver` pseudo-class expects a static value in the first or second position",
                )),
            };
        if semver::Range::parse(query).is_err() {
            return Err(Error::new(
                "EQUERYINVALIDSEMVER",
                format!("`{query}` is not a valid semver version or range"),
            ));
        }
        Ok(Self {
            query,
            matcher,
            op,
            version: semver::SemVer::parse(query).is_ok(),
        })
    }

    pub(super) fn test(&self, pkg: &Value) -> Result<bool, Error> {
        let Self {
            query,
            matcher,
            op,
            version,
        } = *self;
        for actual in attribute_values(pkg, matcher, true)?
            .iter()
            .filter_map(|v| v.as_str())
        {
            let exact = semver::SemVer::parse(actual).is_ok();
            if !exact && semver::Range::parse(actual).is_err() {
                continue;
            }
            let mode = match (op, version, exact) {
                ("infer", true, true) => "eq",
                ("infer", false, false) => "intersects",
                ("infer", _, _) => "satisfies",
                _ => op,
            };
            let (a, b) = if version {
                (query, actual)
            } else {
                (actual, query)
            };
            let matched = match mode {
                "intersects" => semver::intersects(actual, query).unwrap_or(false),
                "subset" => semver::subset(actual, query).unwrap_or(false),
                "satisfies" | "ltr" | "gtr" if !version && !exact => false,
                "satisfies" => semver::satisfies(a, b),
                "ltr" => semver::ltr(a, b).unwrap_or(false),
                "gtr" => semver::gtr(a, b).unwrap_or(false),
                "eq" | "neq" | "gt" | "gte" | "lt" | "lte" => {
                    version
                        && exact
                        && semver::compare(actual, query).is_ok_and(|o| match mode {
                            "eq" => o.is_eq(),
                            "neq" => !o.is_eq(),
                            "gt" => o.is_gt(),
                            "gte" => o.is_ge(),
                            "lt" => o.is_lt(),
                            "lte" => o.is_le(),
                            _ => false,
                        })
                }
                // npm checks the operator only for a valid attribute value.
                _ => {
                    return Err(Error::new(
                        "EQUERYINVALIDOPERATOR",
                        format!("`semver.{op}` is not a supported operator."),
                    ))
                }
            };
            if matched {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
