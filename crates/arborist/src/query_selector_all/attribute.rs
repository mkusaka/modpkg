use super::parser::{boundaries, compound, escaped_char, split, steps, unquote};
use crate::Error;
use modpkg_node_semver as semver;
use serde_json::Value;
use std::borrow::Cow;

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

// postcss-selector-parser tokenizes punctuation only outside quoted strings
// and CSS escapes. Reuse the selector scanner to avoid splitting a value
// such as "url?a=1" at its second equals sign.
fn attribute_operator(inner: &str) -> Result<Option<usize>, Error> {
    let mut operator = None;
    let mut previous = 0;
    for (index, token) in boundaries(inner, "=!,:;[(")? {
        let message = match token {
            '=' if index == 0 && inner.len() == 1 => "Expected an attribute.".to_owned(),
            '=' if index == 0 => r#"Expected an attribute, found "=" instead."#.to_owned(),
            '=' if operator.is_none() || inner[previous..index].trim().is_empty() => {
                operator.get_or_insert(index);
                previous = index + 1;
                continue;
            }
            '=' => r#"Unexpected "=" found; an operator was already defined."#.to_owned(),
            _ => format!(r#"Unexpected "{token}" found."#),
        };
        return Err(Error::new("EQUERYNOSELECTOR", message));
    }
    Ok(operator)
}

impl<'a> AttributeMatcher<'a> {
    pub(super) fn parse(mut matcher: &'a str) -> Result<Self, Error> {
        let pseudo = matcher.starts_with(":attr(");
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
        let (key, op, value) = if let Some(index) = attribute_operator(inner)? {
            let left = inner[..index].trim();
            let right = &inner[index + 1..];
            let op = match left.as_bytes().last() {
                Some(b'~') => "~=",
                Some(b'*') => "*=",
                Some(b'|') => "|=",
                Some(b'^') => "^=",
                Some(b'$') => "$=",
                _ => "=",
            };
            let key = &left[..left.len() + 1 - op.len()];
            let op = if right.trim_start().starts_with('=') {
                "=="
            } else {
                op
            };
            (key, op, right.trim())
        } else {
            (inner, "", "")
        };
        // qualifiedAttribute keeps the raw key spelling, unlike the decoded value.
        let key = match key.trim() {
            "" if pseudo && inner.is_empty() => return Err(super::undefined_property("replace")),
            "" if inner.is_empty() => "undefined",
            key => key,
        };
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

    fn test(&self, val: &Value) -> Result<bool, Error> {
        // A repeated equals sign is tokenized as one unsupported operator.
        // npm dispatches operators only for string and numeric operands,
        // after filtering and applying the empty-string fallback.
        if self.op == "==" {
            let applicable = |v: &Value| !truthy(v) || v.is_string() || v.is_number();
            if val
                .as_array()
                .map_or_else(|| applicable(val), |items| items.iter().any(applicable))
            {
                return Err(Error::new(
                    "EQUERYTARGET",
                    "attributeOperators[operator] is not a function",
                ));
            }
        }
        Ok(test(val, self.op, &self.value, self.insensitive))
    }

    pub(super) fn matches(&self, pkg: &Value) -> Result<bool, Error> {
        if self.path.is_empty() {
            return self.test(&pkg[self.key]);
        }
        for obj in self.objects(pkg, false)? {
            if self.test(&Self::property(obj, self.key)?)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn property<'b>(obj: Cow<'b, Value>, key: &str) -> Result<Cow<'b, Value>, Error> {
        if obj.is_null() {
            return Err(Error::new(
                "EQUERYTARGET",
                format!("Cannot read properties of null (reading '{key}')"),
            ));
        }
        // attrPseudo can reach strings and nested arrays after flatMap.
        // JS string offsets and length count UTF-16 code units.
        if let Some(text) = obj.as_str() {
            if key == "length" {
                return Ok(Cow::Owned(Value::from(text.encode_utf16().count())));
            }
            if let Some(value) = crate::node::string_index(text, key) {
                return Ok(Cow::Owned(Value::String(value)));
            }
            return Ok(Cow::Borrowed(&Value::Null));
        }
        // Only computed scalars are owned, so array and object results
        // can keep borrowing the manifest even for deeply nested paths.
        let Cow::Borrowed(value) = obj else {
            return Ok(Cow::Borrowed(&Value::Null));
        };
        if let (Value::Array(items), "length") = (value, key) {
            return Ok(Cow::Owned(Value::from(items.len())));
        }
        let field = crate::node::dependency_metadata(value, key).unwrap_or(&Value::Null);
        Ok(Cow::Borrowed(field))
    }

    fn objects<'b>(&self, pkg: &'b Value, semver: bool) -> Result<Vec<Cow<'b, Value>>, Error> {
        let mut objects = vec![Cow::Borrowed(pkg)];
        for key in &self.path {
            let mut next = Vec::new();
            for obj in objects {
                let item = match key {
                    Some(key) => Self::property(obj, key)?,
                    None => obj,
                };
                if let Cow::Borrowed(Value::Array(array)) = item {
                    next.extend(array.iter().map(Cow::Borrowed));
                } else if key.is_none() || truthy(&item) {
                    // An array delimiter calls flat(), which retains false,
                    // zero and null alongside other matching objects.
                    next.push(item);
                }
            }
            if key.is_some() && next.iter().all(|item| !truthy(item)) {
                return Ok(Vec::new());
            }
            objects = next;
            // semverPseudo returns from inside its lookup loop after the
            // first property. Ordinary :attr walks the whole path.
            if semver && key.is_some() {
                return Ok(objects);
            }
        }
        // With only delimiters, semverPseudo runs out of lookup steps
        // before it reaches nodeMatches. Plain :attr still calls some().
        if semver && !self.path.is_empty() {
            return Ok(Vec::new());
        }
        Ok(objects)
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
        for obj in self.matcher.objects(pkg, true)? {
            let value = AttributeMatcher::property(obj, self.matcher.key)?;
            // A bare attribute must accept empty strings as semver "*".
            if !self.matcher.op.is_empty() && !self.matcher.test(&value)? {
                continue;
            }
            let Some(actual) = value.as_str() else {
                continue;
            };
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

// npm/cli 7acc3775 lib/query-selector-all.js attrPseudo and attributeMatch.
// npm 11.21.3 flattens one level per property and tests indexed values
// on the resulting strings or arrays, including intermediate lookups.
#[cfg(test)]
#[test]
fn attribute_paths_follow_string_and_array_properties() {
    use serde_json::json;

    let pkg = json!({
        "keywords":["foo","💬"],"username":"abc","metadata":[["abc","def"],["x"]]
    });
    for (selector, expected) in [
        (":attr(keywords,[length=2])", true),
        (":attr(keywords,[length=1])", false),
        (":attr(keywords,[0=f])", true),
        (":attr(username,[2=c])", true),
        (":attr(username,[02=c])", false),
        (":attr(metadata,[0=abc])", true),
        (":attr(metadata,[00=abc])", false),
        (":attr(metadata,[length=2])", true),
        (":attr(metadata,0,[length=3])", true),
        (":attr(keywords,0,[length=1])", true),
    ] {
        let matcher = AttributeMatcher::parse(selector).unwrap();
        assert_eq!(matcher.matches(&pkg).unwrap(), expected, "{selector}");
    }
}

// npm/cli 7acc3775 semverPseudo uses the same indexed property lookup.
#[cfg(test)]
#[test]
fn semver_matches_the_indexed_version_in_a_nested_array() {
    let pkg = serde_json::json!({"metadata":[["1.0.0","def"],["invalid"]]});
    for (args, expected) in [
        ("1.0.0,:attr(metadata,[0])", true),
        (":attr(metadata,[0]),1.0.0", true),
        ("1.1.0,:attr(metadata,[0])", false),
    ] {
        let filter = SemverFilter::parse(args).unwrap();
        assert_eq!(filter.test(&pkg).unwrap(), expected, "{args}");
    }
}

// npm/cli 7acc3775 @npmcli/query fixupAttr and Arborist's
// test/query-selector-all.js nested :attr(funding, :attr(...)) cases.
#[cfg(test)]
#[test]
fn nested_attribute_delimiters_preserve_falsy_array_elements() {
    use serde_json::json;

    let empty = AttributeMatcher::parse(r#":attr(funding,:attr([type=""]))"#).unwrap();
    for value in [json!(false), json!(0), json!("")] {
        let mixed = json!({"funding":[value,{"type":"GitHub"}]});
        assert!(empty.matches(&mixed).unwrap());
        assert!(!empty.matches(&json!({"funding":[value]})).unwrap());
    }
    let typed = AttributeMatcher::parse(":attr(funding,:attr([type]))").unwrap();
    let first = json!({"funding":[null,{"type":"GitHub"}]});
    assert_eq!(typed.matches(&first).unwrap_err().code, "EQUERYTARGET");
    let last = json!({"funding":[{"type":"GitHub"},null]});
    assert!(typed.matches(&last).unwrap());
}

#[cfg(test)]
#[test]
fn semver_needs_a_property_after_a_leading_array_delimiter() {
    let pkg = serde_json::json!({"version":"1.0.0","meta":{"version":"2.0.0"}});
    for (args, expected) in [
        ("1.0.0,:attr([version])", true),
        ("1.0.0,:attr(:attr([version]))", false),
        ("2.0.0,:attr(:attr(meta,[version]))", true),
    ] {
        let filter = SemverFilter::parse(args).unwrap();
        assert_eq!(filter.test(&pkg).unwrap(), expected, "{args}");
    }
}
