// Port of the getter and setter from npm/cli lib/utils/queryable.js.
use serde_json::{Map, Value};

// None represents npm's append symbol, distinct from a literal empty key.
// Getters reject it only if traversal actually reaches that component.
fn parse_keys(mut key: &str) -> Vec<Option<&str>> {
    let mut parts = Vec::new();
    key = key.trim();
    if key.is_empty() {
        return vec![Some("")];
    }
    let mut brackets = true;
    // An initial bracket has no preceding property to index.
    if key.starts_with('[')
        && !key.starts_with("[]")
        && let Some(end) = key.find(']')
    {
        parts.push(Some(&key[..=end]));
        key = key[end + 1..].strip_prefix('.').unwrap_or(&key[end + 1..]);
    }
    while !key.is_empty() {
        if brackets
            && let Some(rest) = key.strip_prefix('[')
            && let Some((k, tail)) = rest.split_once(']')
        {
            parts.push((!k.is_empty()).then_some(k));
            key = tail;
        } else {
            let mut i = key.find(['.', '[']).unwrap_or(key.len());
            if key[i..].starts_with('[') {
                // Unpaired brackets belong to the property itself.
                brackets = brackets && key[i..].contains(']');
                if !brackets {
                    i = key.find('.').unwrap_or(key.len());
                }
            }
            parts.push(Some(&key[..i]));
            key = &key[i..];
            if key == "." {
                parts.push(Some(""));
            }
        }
        key = key.strip_prefix('.').unwrap_or(key);
    }
    parts
}

fn property_index(key: &str) -> Option<usize> {
    if key.starts_with('+') || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    key.parse().ok()
}

// Queryable's setter applies Number(key) before editing an array. A
// getter uses the original spelling for lookup, even for numeric keys.
pub(crate) fn numeric_key(key: &str) -> Option<f64> {
    let key = key.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if key.is_empty() {
        return Some(0.0);
    }
    let radix = match key.as_bytes() {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'o' | b'O', ..] => 8,
        [b'0', b'b' | b'B', ..] => 2,
        _ => {
            // Rust also accepts "inf" and case variants, unlike Number().
            return match key {
                "Infinity" | "+Infinity" => Some(f64::INFINITY),
                "-Infinity" => Some(f64::NEG_INFINITY),
                _ if key.contains(['i', 'I']) => None,
                _ => key.parse::<f64>().ok().filter(|n| !n.is_nan()),
            };
        }
    };
    let digits = &key[2..];
    if digits.starts_with('+') {
        return None;
    }
    u128::from_str_radix(digits, radix).ok().map(|n| n as f64)
}

fn string_property(value: &str, key: &str) -> Option<Value> {
    if key == "length" {
        return Some(value.encode_utf16().count().into());
    }
    let index = property_index(key)?;
    let unit = value.encode_utf16().nth(index)?;
    Some(String::from_utf16_lossy(&[unit]).into())
}

fn validate(data: &Value) -> Result<(), String> {
    if !data.is_object() && !data.is_array() {
        return Err("ENOQUERYABLEOBJ: Queryable needs an object to query properties from.".into());
    }
    Ok(())
}

/// npm view unwraps singleton values in text mode. JSON and pkg get retain arrays.
pub fn get<'a>(projection: &'a Value, field: &str) -> Option<&'a Value> {
    let value = projection.get(field)?;
    match value.as_array() {
        Some(items) if items.len() <= 1 => items.first(),
        _ => Some(value),
    }
}

pub fn query(data: &Value, fields: &[String]) -> Result<Value, String> {
    // The scalar Queryable.ALL sentinel is distinct from a field list
    // containing one empty property name, as passed by npm pkg get.
    if matches!(fields, [field] if field.is_empty()) {
        validate(data)?;
        return Ok(serde_json::json!({"": data}));
    }
    query_fields(data, fields)
}

pub fn query_fields(data: &Value, fields: &[String]) -> Result<Value, String> {
    project(data, fields, None).map(|(result, _)| result)
}

// Queryable.getter returns early when expanding an array, without
// unwrapping singleton values. The keys of absent properties still count
// in view's field selection before JSON serialization omits their values.
pub type Expanded = std::collections::BTreeMap<String, bool>;

pub fn view(data: &Value, fields: &[String]) -> Result<Option<(Value, Expanded)>, String> {
    let mut expanded = Expanded::new();
    if fields.is_empty() || matches!(fields, [field] if field.is_empty()) {
        return Ok(Some((query(data, fields)?, expanded)));
    }
    let (result, matched) = project(data, fields, Some(&mut expanded))?;
    Ok(matched.then_some((result, expanded)))
}

fn project(
    data: &Value,
    fields: &[String],
    mut expanded: Option<&mut Expanded>,
) -> Result<(Value, bool), String> {
    validate(data)?;
    if fields.is_empty() {
        return Ok((data.clone(), true));
    }
    let mut expanded_array = false;
    let mut result = Map::new();
    'query: for field in fields {
        let mut cur = data;
        let mut text;
        let mut label = String::new();
        for part in parse_keys(field) {
            let k = part.ok_or(
                "EINVALIDSYNTAX: Empty brackets are not valid syntax for retrieving values.",
            )?;
            if expanded.is_some() && cur.is_null() {
                return Err("Cannot convert undefined or null to object".into());
            }
            let next = if let Some(items) = cur.as_array() {
                // Number(k) classifies the query, but JS property lookup
                // still uses k verbatim. "01" is not the index "1".
                if numeric_key(k).is_some_and(|n| n.fract() == 0.0) {
                    property_index(k).and_then(|index| items.get(index))
                } else {
                    // An empty expansion returns a truthy {} from getter.
                    // A missing property returns undefined instead.
                    expanded_array = true;
                    for (idx, item) in items.iter().enumerate() {
                        let value = item
                            .get(k)
                            .cloned()
                            .or_else(|| item.as_str().and_then(|s| string_property(s, k)));
                        if value.is_none() && expanded.is_none() {
                            continue;
                        }
                        let name = format!("{label}[{idx}].{k}");
                        if let Some(keys) = expanded.as_deref_mut() {
                            if item.is_null() {
                                return Err(format!(
                                    "Cannot read properties of null (reading '{k}')"
                                ));
                            }
                            // Array length is an own property even though
                            // JSON serialization only emits its elements.
                            let value = match (k, item) {
                                ("length", Value::Array(a)) => Some(a.len().into()),
                                _ => value,
                            };
                            keys.insert(name.clone(), value.is_some());
                            result.insert(name, value.unwrap_or(Value::Null));
                        } else if let Some(value) = value {
                            result.insert(name, value);
                        }
                    }
                    continue 'query;
                }
            } else if let Some(value) = cur.as_str() {
                text = string_property(value, k);
                text.as_ref()
            } else {
                cur.get(k)
            };
            let Some(next) = next else { continue 'query };
            cur = next;
            label.push_str(k);
        }
        if let Some(keys) = expanded.as_deref_mut() {
            keys.remove(field);
        }
        result.insert(field.clone(), cur.clone());
    }
    let matched = expanded_array || !result.is_empty();
    Ok((Value::Object(result), matched))
}

/// A missing value represents the upstream delete symbol.
pub fn setter(
    data: &mut Value,
    key: &str,
    value: Option<Value>,
    force: bool,
) -> Result<(), String> {
    validate(data)?;
    let keys = parse_keys(key);
    if keys.is_empty() || keys.len() > 120 {
        return Err("EINVALIDSYNTAX: invalid property depth".into());
    }
    // Reject invalid paths before constructing any intermediate keys.
    for &k in keys.iter().flatten() {
        if matches!(k, "__proto__" | "prototype" | "constructor") {
            return Err(format!("EFORBIDDENKEY: Forbidden key: \"{k}\""));
        }
    }
    let mut current = data;
    let mut sparse_budget = 100_000usize;
    for (position, part) in keys.iter().copied().enumerate() {
        let k = part.unwrap_or_default();
        let last = position + 1 == keys.len();
        let number = part.and_then(numeric_key);
        let index = number
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= usize::MAX as f64)
            .map(|n| n as usize);
        let array_key = index.is_some() || part.is_none();
        if position > 0 && current.as_object().is_some_and(Map::is_empty) && array_key {
            *current = Value::Array(Vec::new());
        }
        if force && current.is_array() && !array_key {
            let array = current.take();
            *current = Value::Object(
                array
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(i, item)| (i.to_string(), item.clone()))
                    .collect(),
            );
        }
        if current.is_array() {
            let items = current.as_array_mut().unwrap();
            let index = if last
                && value.is_none()
                && let Some(offset) = k
                    .strip_prefix('-')
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|n| *n > 0)
            {
                items.len().saturating_sub(offset)
            } else if part.is_none() {
                items.len()
            } else {
                index.ok_or_else(|| format!("ENOADDPROP: Can't add property {key} to an Array."))?
            };
            if last && value.is_none() {
                if index < items.len() {
                    items.remove(index);
                }
                return Ok(());
            }
            if index >= items.len() {
                sparse_budget = sparse_budget
                    .checked_sub(index - items.len())
                    .ok_or("EINVALIDSYNTAX: sparse array is too large")?;
                items.resize(index + 1, Value::Null);
            }
            current = &mut items[index];
        } else {
            if part.is_none() {
                return Err("ENOAPPEND: Can't use append syntax in non-Array element".into());
            }
            let map = current
                .as_object_mut()
                .ok_or("EINVALIDSYNTAX: expected object")?;
            // npm converts numeric setter keys before descending into
            // objects too. Getters still use the literal property name.
            let mut buffer = ryu_js::Buffer::new();
            let k = match number {
                Some(n) => buffer.format(n),
                None => k,
            };
            if last && value.is_none() {
                map.shift_remove(k);
                return Ok(());
            }
            current = map.entry(k).or_insert(Value::Null);
        }
        if last {
            *current = value.unwrap_or(Value::Null);
            return Ok(());
        }
        if !current.is_object() && !current.is_array() {
            if !current.is_null() && !force && value.is_some() {
                return Err(format!(
                    "EOVERRIDEVALUE: Property {k} already exists and is not an Array or Object."
                ));
            }
            *current = Value::Object(Map::new());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // npm/cli 7acc3775 lib/utils/queryable.js converts numeric keys to
    // Number before object assignment, even outside the array index range.
    #[test]
    fn object_keys_use_javascript_number_strings() {
        let mut data = json!({"config": {"x": 1}});
        for (raw, name) in [
            ("1.50", "1.5"),
            ("1e-7", "1e-7"),
            ("1e21", "1e+21"),
            ("9007199254740993", "9007199254740992"),
            ("0x100000000", "4294967296"),
            ("+Infinity", "Infinity"),
            ("-inf", "-inf"),
            ("NaN", "NaN"),
            ("0x+1", "0x+1"),
            ("  ", "0"),
            ("-0", "0"),
        ] {
            let key = format!("config[{raw}]");
            setter(&mut data, &key, Some(json!(raw)), false).unwrap();
            assert_eq!(data["config"][name], raw);
            setter(&mut data, &key, None, false).unwrap();
            assert_eq!(data, json!({"config": {"x": 1}}));
        }
    }
}
