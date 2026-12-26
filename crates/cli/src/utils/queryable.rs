// Port of the getter from npm/cli lib/utils/queryable.js.
use serde_json::{Map, Value};

fn parse_keys(mut key: &str) -> Result<Vec<&str>, String> {
    let mut parts = Vec::new();
    key = key.trim();
    while !key.is_empty() {
        if let Some(rest) = key.strip_prefix('[') {
            let (k, tail) = rest
                .split_once(']')
                .ok_or("EINVALIDSYNTAX: unmatched bracket")?;
            if k.is_empty() {
                return Err(
                    "EINVALIDSYNTAX: Empty brackets are not valid syntax for retrieving values."
                        .into(),
                );
            }
            parts.push(k);
            key = tail;
        } else {
            let i = key.find(['.', '[']).unwrap_or(key.len());
            parts.push(&key[..i]);
            key = &key[i..];
        }
        key = key.strip_prefix('.').unwrap_or(key);
    }
    Ok(parts)
}

pub fn query(data: &Value, fields: &[String]) -> Result<Value, String> {
    if fields.is_empty() {
        return Ok(data.clone());
    }
    let mut result = Map::new();
    'query: for field in fields {
        let mut cur = data;
        let mut label = String::new();
        for k in parse_keys(field)? {
            let next = if let Some(items) = cur.as_array() {
                if let Ok(index) = k.parse::<usize>() {
                    items.get(index)
                } else {
                    for (idx, item) in items.iter().enumerate() {
                        if let Some(v) = item.get(k) {
                            result.insert(format!("{label}[{idx}].{k}"), v.clone());
                        }
                    }
                    continue 'query;
                }
            } else {
                cur.get(k)
            };
            let Some(next) = next else { continue 'query };
            cur = next;
            label.push_str(k);
        }
        result.insert(field.clone(), cur.clone());
    }
    Ok(Value::Object(result))
}
