//! JSON subset of Node's util.inspect for npm pkg get.
use super::inspect_string;
use serde_json::Value;
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

fn style(text: String, color: bool, code: u8) -> String {
    if color {
        let reset = if code == 1 { 22 } else { 39 };
        format!("\x1b[{code}m{text}\x1b[{reset}m")
    } else {
        text
    }
}

// Only the formatter emits escapes. Manifest strings are quoted first.
fn visible(text: &str) -> Cow<'_, str> {
    if !text.contains('\x1b') {
        return Cow::Borrowed(text);
    }
    let mut parts = text.split("\x1b[");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if let Some((_, rest)) = part.split_once('m') {
            plain.push_str(rest);
        }
    }
    Cow::Owned(plain)
}

fn property(key: &str, color: bool) -> String {
    if key == "__proto__" {
        "['__proto__']".into()
    } else if !key.is_empty()
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        key.into()
    } else {
        style(inspect_string(key), color, 32)
    }
}

/// A single field goes through util.format's default inspection depth.
/// Multiple projections explicitly request depth five in commands/pkg.js.
pub(super) fn render(value: &Value, limit: Option<usize>, color: bool) -> String {
    format_value(value, limit, 0, &mut 0, color)
}

// npm/cli 7acc3775 commands/pkg.js leaves util.inspect's maxStringLength
// at its default even when it disables the limit on the number of items.
fn inspect_text(text: &str, indent: usize, color: bool) -> String {
    const LIMIT: usize = 10_000;
    let mut units = 0;
    let mut end = text.len();
    let mut high = None;
    for (index, ch) in text.char_indices() {
        if units + ch.len_utf16() > LIMIT {
            end = index;
            if units < LIMIT {
                high = Some(ch.encode_utf16(&mut [0; 2])[0]);
            }
            break;
        }
        units += ch.len_utf16();
    }
    let shown = &text[..end];
    let mut result = String::new();
    let mut rest = shown;
    if units + indent + 4 > 80 {
        while let Some((line, next)) = rest.split_once('\n') {
            if next.is_empty() && high.is_none() {
                break;
            }
            let part = &rest[..=line.len()];
            result.push_str(&style(inspect_string(part), color, 32));
            result.push_str(" +\n");
            result.extend(std::iter::repeat_n(' ', indent + 2));
            rest = next;
        }
    }
    let mut last = inspect_string(rest);
    if let Some(unit) = high {
        // JavaScript can slice a surrogate pair in half. Insert its escape
        // after quoting so it is not displayed as a literal backslash.
        last.insert_str(last.len() - 1, &format!("\\u{unit:04x}"));
    }
    result.push_str(&style(last, color, 32));
    if end < text.len() {
        let more = text[end..].encode_utf16().count() - usize::from(high.is_some());
        let suffix = if more == 1 { "" } else { "s" };
        result.push_str(&format!("... {more} more character{suffix}"));
    }
    result
}

fn format_value(
    value: &Value,
    limit: Option<usize>,
    depth: usize,
    current: &mut usize,
    color: bool,
) -> String {
    let indent = depth * 2;
    let (open, close) = match value {
        Value::Array(items) if !items.is_empty() => ('[', ']'),
        Value::Object(fields) if !fields.is_empty() => ('{', '}'),
        Value::String(text) if limit.is_some() => return inspect_text(text, indent, color),
        Value::String(text) => return style(inspect_string(text), color, 32),
        Value::Bool(_) => return style(value.to_string(), color, 33),
        Value::Number(n) => return style(super::number_text(n), color, 33),
        Value::Null => return style("null".into(), color, 1),
        _ => return value.to_string(),
    };
    if limit.is_some_and(|max| depth > max) {
        let label = if value.is_array() {
            "[Array]"
        } else {
            "[Object]"
        };
        return style(label.into(), color, 36);
    }

    *current = depth + 1;
    let mut child = |item: &Value| format_value(item, limit, depth + 1, current, color);
    let mut grouped = false;
    let entries: Vec<String> = match value {
        Value::Array(items) => {
            let count = if limit == Some(2) {
                items.len().min(100)
            } else {
                items.len()
            };
            let mut lines = items[..count].iter().map(child).collect::<Vec<_>>();
            if limit.is_some() && count > 6 {
                grouped = group_array(&mut lines, items, indent);
            }
            if count < items.len() {
                let more = items.len() - count;
                let suffix = if more == 1 { "" } else { "s" };
                lines.push(format!("... {more} more item{suffix}"));
            }
            lines
        }
        Value::Object(fields) => fields
            .iter()
            .map(|(key, item)| format!("{}: {}", property(key, color), child(item)))
            .collect(),
        _ => unreachable!(),
    };

    // reduceToSingleString reserves two separators per field, indentation,
    // the opening delimiter and ten more UTF-16 units of headroom.
    let mut size = 2 * entries.len() + indent + 11;
    let compact = limit.is_none()
        || (!grouped
            && *current - depth <= 3
            && size <= 80
            && entries.iter().all(|entry| {
                if entry.contains('\n') {
                    return false;
                }
                size += visible(entry).encode_utf16().take(81 - size).count();
                size <= 80
            }));
    if compact {
        format!("{open} {} {close}", entries.join(", "))
    } else {
        let pad = " ".repeat(indent);
        let lines = entries.join(&format!(",\n{pad}  "));
        format!("{open}\n{pad}  {lines}\n{pad}{close}")
    }
}

// Node's groupArrayElements chooses a roughly square grid with a bias
// toward shorter entries. Numeric lists align on their right edges.
fn group_array(lines: &mut Vec<String>, items: &[Value], indent: usize) -> bool {
    // Grouping aligns displayed columns. The wrapping calculation above
    // uses JavaScript string length, which counts UTF-16 code units.
    let widths = lines.iter().map(|s| visible(s).width()).collect::<Vec<_>>();
    let cell = widths.iter().max().copied().unwrap_or_default() + 2;
    let total = widths.iter().sum::<usize>() + 2 * widths.len();
    if cell * 3 + indent >= 80 || (cell > 8 && total <= 5 * cell) {
        return false;
    }
    // The trailing count is included in the divisor, not in column widths.
    let entries = lines.len() + usize::from(lines.len() < items.len());
    let bias = (cell as f64 - total as f64 / entries as f64).sqrt();
    let width = (cell as f64 - 3.0 - bias).max(1.0);
    let columns = ((2.5 * width * lines.len() as f64).sqrt() / width).round() as usize;
    let columns = columns.min((80 - indent) / cell).min(12);
    if columns <= 1 {
        return false;
    }
    let mut sizes = vec![0; columns];
    for (i, &size) in widths.iter().enumerate() {
        sizes[i % columns] = sizes[i % columns].max(size);
    }
    let numeric = items.iter().take(entries).all(Value::is_number);
    let mut rows = Vec::with_capacity(lines.len().div_ceil(columns));
    for (row, cells) in lines.chunks(columns).enumerate() {
        let mut line = String::new();
        for (col, item) in cells.iter().enumerate() {
            let spaces = sizes[col] - widths[row * columns + col];
            if numeric {
                line.extend(std::iter::repeat_n(' ', spaces));
            }
            line.push_str(item);
            if col + 1 < cells.len() {
                line.push_str(", ");
                if !numeric {
                    line.extend(std::iter::repeat_n(' ', spaces));
                }
            }
        }
        rows.push(line);
    }
    *lines = rows;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inspect_counts_utf16_and_leaves_the_truncation_notice_uncolored() {
        let prefix = "x".repeat(9999);
        let value = json!(format!("{prefix}🚀"));
        assert_eq!(
            render(&value, Some(2), true),
            format!("\x1b[32m'{prefix}\\ud83d'\x1b[39m... 1 more character")
        );
        let value = json!(format!("{prefix}\n🚀"));
        assert_eq!(
            render(&value, Some(5), false),
            format!("'{prefix}\\n'... 2 more characters")
        );
        assert_eq!(
            inspect_text(&format!("{prefix}a"), 0, false),
            format!("'{prefix}a'")
        );
    }

    #[test]
    fn compact_boundary_ignores_style_and_counts_surrogate_pairs() {
        for color in [false, true] {
            let fits = json!({ "a": "🚀".repeat(31) });
            let wraps = json!({ "a": format!("{}x", "🚀".repeat(31)) });
            assert!(!render(&fits, Some(2), color).contains('\n'));
            assert!(render(&wraps, Some(2), color).contains('\n'));
            assert!(!render(&wraps, None, color).contains('\n'));
        }
    }

    #[test]
    fn group_numbers_and_limit_only_the_single_projection() {
        let values = json!([1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(
            render(&values, Some(2), false),
            "[\n  1, 2, 3, 4,\n  5, 6, 7\n]"
        );
        let values = json!(vec![42; 101]);
        assert!(render(&values, Some(2), false).ends_with("... 1 more item\n]"));
        assert_eq!(render(&values, Some(5), false).matches("42").count(), 101);
    }
}
