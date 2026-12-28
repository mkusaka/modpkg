use super::parser::{compound, escaped_char, split, steps, unquote};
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
    let mut chars = raw.char_indices().peekable();
    let quote = chars.next_if(|(_, ch)| matches!(ch, '\'' | '"'));
    let quote = quote.map(|(_, c)| c);
    let mut value = String::new();
    while let Some((_, ch)) = chars.next() {
        if quote == Some(ch) || quote.is_none() && ch.is_ascii_whitespace() {
            break;
        }
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        value.push(escaped_char(&mut chars).unwrap_or(ch));
    }
    let flag = chars.find(|(_, c)| !c.is_ascii_whitespace());
    let insensitive =
        matches!(flag, Some((_, 'i' | 'I'))) && chars.all(|(_, c)| c.is_ascii_whitespace());
    (value, insensitive)
}

// Keep the parsed attribute and lookup path for every candidate of a
// selector. npm validates this syntax before visiting any inventory node.
pub(super) struct AttributeMatcher<'a> {
    // None is @npmcli/query's arrayDelimiter, not a literal property name.
    path: Vec<Option<String>>,
    key: &'a str,
    op: &'static str,
    value: String,
    insensitive: bool,
}

fn first_token(selector: &str) -> Result<&str, Error> {
    let Some(&(_, step)) = steps(selector)?.first() else {
        return Ok(selector);
    };
    Ok(compound(step)?[0])
}

impl<'a> AttributeMatcher<'a> {
    pub(super) fn parse(mut matcher: &'a str) -> Result<Self, Error> {
        let mut path = Vec::new();
        while let Some(inner) = matcher
            .strip_prefix(":attr(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let mut parts = split(inner)?;
            if parts.contains(&"") {
                return Err(super::undefined_property("type"));
            }
            matcher = first_token(parts.pop().unwrap_or_default())?;
            // fixupAttr uses only the leading tag of each lookup selector.
            for part in parts {
                let token = first_token(part)?;
                if !token.starts_with(['#', '[', ':', '.', '*', '"', '\'', '>', '+', '~', '&']) {
                    path.push(Some(unquote(token)));
                }
            }
            if matcher.starts_with(":attr(") {
                path.push(None);
            }
        }
        if matcher == ":attr" {
            return Err(super::undefined_property("nodes"));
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
        Ok(Self {
            path,
            key,
            op,
            value,
            insensitive,
        })
    }

    pub(super) fn first_key(&self) -> &str {
        self.path
            .first()
            .and_then(Option::as_deref)
            .unwrap_or(self.key)
    }

    pub(super) fn matches(&self, pkg: &Value) -> bool {
        if self.path.is_empty() {
            return test(&pkg[self.key], self.op, &self.value, self.insensitive);
        }
        !self.values(pkg, false).is_empty()
    }

    fn values<'b>(&self, pkg: &'b Value, semver: bool) -> Vec<&'b Value> {
        let mut objects = vec![pkg];
        for key in &self.path {
            let mut next = Vec::new();
            for obj in objects {
                let item = key.as_ref().map_or(obj, |key| &obj[key]);
                if let Some(array) = item.as_array() {
                    next.extend(array);
                } else if truthy(item) {
                    next.push(item);
                }
            }
            objects = next;
            // semverPseudo returns from inside its lookup loop after the
            // first property. Ordinary :attr walks the whole path.
            if semver {
                break;
            }
        }
        objects
            .into_iter()
            .filter_map(|obj| {
                let actual = &obj[self.key];
                // validRange accepts an empty string as "*".
                ((semver && self.op.is_empty())
                    || test(actual, self.op, &self.value, self.insensitive))
                .then_some(actual)
            })
            .collect()
    }
}

// @npmcli/query's fixupSemverSpecs allows the static operand on either
// side of the attribute. The comparison always uses the package value first.
pub(super) struct SemverFilter<'a> {
    query: &'a str,
    pub(super) version_field: bool,
    pub(super) matcher: AttributeMatcher<'a>,
    op: String,
    version: bool,
}

impl<'a> SemverFilter<'a> {
    pub(super) fn parse(args: &'a str) -> Result<Self, Error> {
        let parts = split(args)?;
        let op = parts.get(2).copied().unwrap_or("infer");
        if op.is_empty() {
            return Err(super::undefined_property("type"));
        }
        let op = match op.chars().next() {
            Some('"' | '\'') => attribute_value(op).0,
            Some('[' | ':' | '.' | '#' | '*' | '>' | '~' | '+') => {
                return Err(Error::new(
                    "ESEMVERFUNC",
                    "`:semver` pseudo-class expects a function name as last value",
                ))
            }
            _ => unquote(first_token(op)?),
        };
        if parts.len() > 1 && parts[..2].contains(&"") {
            return Err(super::undefined_property("type"));
        }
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
        let matcher = first_token(matcher)?;
        let version_field = matcher == "[version]";
        let matcher = AttributeMatcher::parse(matcher)?;
        if semver::Range::parse(query).is_err() {
            return Err(Error::new(
                "EQUERYINVALIDSEMVER",
                format!("`{query}` is not a valid semver version or range"),
            ));
        }
        Ok(Self {
            query,
            matcher,
            version_field,
            op,
            version: semver::SemVer::parse(query).is_ok(),
        })
    }

    pub(super) fn test(&self, pkg: &Value) -> Result<bool, Error> {
        let query = self.query;
        let op = self.op.as_str();
        let version = self.version;
        for actual in self
            .matcher
            .values(pkg, true)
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
