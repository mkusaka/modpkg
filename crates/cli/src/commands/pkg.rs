// Partial Rust port of npm/cli lib/commands/pkg.js.
use crate::utils::queryable;
use serde_json::Value;
fn inspect(v: &Value) -> String {
    match v {
        Value::String(s) => format!(
            "'{}'",
            s.replace('\\', "\\\\")
                .replace('\'', "\\'")
                .replace('\n', "\\n")
        ),
        Value::Array(a) if !a.is_empty() => format!(
            "[ {} ]",
            a.iter().map(inspect).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) if !m.is_empty() => format!(
            "{{ {} }}",
            m.iter()
                .map(|(k, v)| {
                    let key = if !k.is_empty()
                        && !k.starts_with(|c: char| c.is_ascii_digit())
                        && k.chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
                    {
                        k.clone()
                    } else {
                        inspect(&Value::String(k.clone()))
                    };
                    format!("{key}: {}", inspect(v))
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => v.to_string(),
    }
}
pub fn get(fields: &[String], json: bool) -> Result<(), String> {
    let data = std::fs::read_to_string("package.json").map_err(|e| format!("package.json: {e}"))?;
    let pkg: Value = serde_json::from_str(data.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("EJSONPARSE: {e}"))?;
    if !pkg.is_object() {
        return Err("EJSONPARSE: expected a package object".into());
    }
    let result = queryable::query(&pkg, fields)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&result).unwrap())
    } else if fields.len() == 1
        && let Some(v) = result.get(&fields[0])
    {
        println!(
            "{}",
            v.as_str().map(str::to_owned).unwrap_or_else(|| inspect(v))
        )
    } else if let Some(m) = result.as_object() {
        for (k, v) in m {
            println!("{k} = {}", inspect(v))
        }
    }
    Ok(())
}
