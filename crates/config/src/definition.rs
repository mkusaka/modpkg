//! npm config definitions for command usage and Markdown help.
//! Type constructors are represented by their names. Other strings are literal choices.
use serde_json::{Value, json};

#[derive(Debug)]
pub struct Definition {
    pub key: String,
    pub default: Value,
    pub types: Value,
    pub default_description: String,
    pub type_description: String,
    pub description: String,
    pub usage: String,
    pub hint: String,
    pub env_export: bool,
    deprecated: String,
    exclusive: Vec<String>,
}

pub fn global_ignore_file() -> Definition {
    Definition::new(Some("global-ignore-file"), json!({
        "type":"Path","default":"",
        "defaultDescription":"The global --prefix setting plus 'etc/npmignore'. For example, '/usr/local/etc/npmignore'",
        "description":"An additional ignore file applied during `npm pack` and `npm publish`, owned by the current user rather than the package. Patterns follow the same syntax as a package's local `.npmignore` file."
    })).expect("valid built-in definition")
}

/// The first permitted local address is always the operating system default.
pub fn local_addresses(interfaces: std::io::Result<Vec<Vec<String>>>) -> Vec<Option<String>> {
    std::iter::once(None)
        .chain(
            interfaces
                .unwrap_or_default()
                .into_iter()
                .flatten()
                .map(Some),
        )
        .collect()
}

impl Definition {
    pub fn new(key: Option<&str>, fields: Value) -> Result<Self, String> {
        let name = key.unwrap_or("null");
        for field in ["type", "description", "default"] {
            if fields.get(field).is_none() {
                return Err(format!("config lacks {field}: {name}"));
            }
        }
        if key.is_none() || name.is_empty() {
            return Err(format!("config lacks key: {name}"));
        }
        for field in fields.as_object().unwrap().keys() {
            if !matches!(
                field.as_str(),
                "type"
                    | "description"
                    | "default"
                    | "defaultDescription"
                    | "deprecated"
                    | "exclusive"
                    | "flatten"
                    | "hint"
                    | "key"
                    | "short"
                    | "typeDescription"
                    | "usage"
                    | "envExport"
                    | "alias"
                    | "required"
            ) {
                return Err(format!("config defines unknown field {field}: {name}"));
            }
        }
        let text = |k: &str| {
            fields[k]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let types = &fields["type"];
        let all = types
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(types));
        let multiple = all.iter().any(|v| v == "Array");
        let boolean = all.iter().any(|v| v == "Boolean");
        let items: Vec<_> = all.iter().filter(|v| *v != "Array").collect();
        let hint = text("hint").unwrap_or_else(|| {
            if types == "Number" {
                "<number>".into()
            } else {
                format!("<{name}>")
            }
        });
        let usage = text("usage").unwrap_or_else(|| {
            let short = text("short").map(|s| format!("-{s}|")).unwrap_or_default();
            let mut flag = format!("{short}--{name}");
            if !types.is_array() {
                if boolean && fields["default"] != false {
                    return format!("{short}--no-{name}");
                }
                if boolean {
                    return flag;
                }
                return format!("{flag} {hint}");
            }
            let options: Vec<_> = items
                .iter()
                .copied()
                .filter(|v| !v.is_null() && *v != "Boolean")
                .collect();
            if options.is_empty() {
                return flag;
            }
            let values = if options
                .iter()
                .all(|v| v.is_string() && constructor(v).is_none())
            {
                format!(
                    "<{}>",
                    options
                        .iter()
                        .filter_map(|v| v.as_str())
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                        .join("|")
                )
            } else {
                hint.clone()
            };
            if boolean {
                flag = format!("--no-{name}|{flag}")
            }
            let usage = format!("{flag} {values}");
            if multiple {
                format!("{usage} [{usage} ...]")
            } else {
                usage
            }
        });
        let type_description = text("typeDescription").unwrap_or_else(|| {
            let names: Vec<_> = items
                .iter()
                .map(|v| {
                    constructor(v)
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect();
            let mut desc = match names.as_slice() {
                [] => String::new(),
                [one] => one.clone(),
                [a, b] => format!("{a} or {b}"),
                [head @ .., last] => format!("{}, or {last}", head.join(", ")),
            };
            if multiple {
                desc.push_str(" (can be set multiple times)")
            }
            desc
        });
        let default = &fields["default"];
        let default_description = text("defaultDescription").unwrap_or_else(|| match default {
            Value::Array(v) => v
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| x.to_string())
                })
                .collect::<Vec<_>>()
                .join(","),
            _ => default.to_string(),
        });
        Ok(Self {
            key: name.into(),
            types: types.clone(),
            default: default.clone(),
            hint,
            usage,
            default_description,
            type_description,
            description: text("description").unwrap_or_default(),
            env_export: fields["envExport"] != false,
            deprecated: text("deprecated").unwrap_or_default(),
            exclusive: fields["exclusive"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect(),
        })
    }

    pub fn deprecation(&self) -> Option<&str> {
        (!self.deprecated.is_empty()).then_some(self.deprecated.as_str())
    }

    pub fn exclusive_keys(&self) -> &[String] {
        &self.exclusive
    }

    pub fn describe(&self, columns: Option<i32>) -> String {
        let width = columns.unwrap_or(80).clamp(20, 80) as usize - 5;
        let mut items = vec![
            format!("Default: {}", unindent(&self.default_description)),
            format!("Type: {}", unindent(&self.type_description)),
        ];
        if !self.deprecated.is_empty() {
            items.push(format!("DEPRECATED: {}", unindent(&self.deprecated)))
        }
        let mut body = format!(
            "* {}\n\n{}\n",
            items.join("\n* "),
            unindent(&self.description)
        );
        if !self.exclusive.is_empty() {
            body.push_str(&format!(
                "\nThis config cannot be used with: `{}`",
                self.exclusive.join("`, `")
            ))
        }
        body.push('\n');
        if !self.env_export {
            body.push_str("\nThis value is not exported to the environment for child processes.\n")
        }
        let mut code = false;
        let paragraphs = body
            .split("\n\n")
            .map(|block| {
                if code || block.starts_with("```") {
                    code = !block.ends_with("```");
                    block.to_owned()
                } else if let Some(list) = block.strip_prefix('*') {
                    list.trim()
                        .split("\n* ")
                        .map(|s| format!("* {}", wrap(s, width).replace('\n', "\n  ")))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    wrap(block, width)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        format!("#### `{}`\n\n{paragraphs}", self.key)
    }
}

fn constructor(value: &Value) -> Option<&str> {
    match value.as_str()? {
        name @ ("Number" | "String" | "Date" | "Boolean" | "Path" | "URL") => Some(name),
        "Umask" => Some("Octal numeric string in range 0000..0777 (0..511)"),
        "SemVer" => Some("SemVer string"),
        _ => None,
    }
}
fn unindent(text: &str) -> String {
    let spaces = text
        .split('\n')
        .skip(1)
        .find(|s| s.starts_with(' '))
        .map_or(0, |s| s.len() - s.trim_start_matches(' ').len());
    text.replace(&format!("\n{}", " ".repeat(spaces)), "\n")
        .trim()
        .to_string()
}
fn wrap(text: &str, width: usize) -> String {
    let mut result = String::new();
    let mut line = 0;
    for word in text.split_whitespace() {
        let len = word.encode_utf16().count();
        if line > 0 {
            if line + len > width {
                result.push('\n');
                line = 0
            } else {
                result.push(' ');
                line += 1
            }
        }
        result.push_str(word);
        line += len;
    }
    result
}

/// Documentation fields only, in @npmcli/config declaration order. The bool
/// indicates a flatten callback. Never apply these examples as runtime defaults.
/// Generated by tools/config-reference.cjs from the pinned npm/cli source.
pub fn reference() -> Result<Vec<(Definition, bool)>, String> {
    let rows: Vec<(String, Value)> =
        serde_json::from_str(include_str!("reference.json")).map_err(|error| error.to_string())?;
    rows.into_iter()
        .map(|(key, fields)| {
            let flattened = fields["flatten"] == true;
            Ok((Definition::new(Some(&key), fields)?, flattened))
        })
        .collect()
}

/// npm documents active definitions first and places deprecated options last.
pub fn markdown() -> Result<String, String> {
    let mut rows = reference()?;
    rows.sort_by(|(a, _), (b, _)| {
        let key = |d: &Definition| !d.deprecated.is_empty();
        key(a).cmp(&key(b)).then_with(|| a.key.cmp(&b.key))
    });
    Ok(rows
        .into_iter()
        .map(|(definition, _)| definition.describe(None))
        .collect::<Vec<_>>()
        .join("\n\n"))
}
