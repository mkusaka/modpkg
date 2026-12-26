//! Token boundaries for npm dependency selectors. Quoted values, bracket
//! expressions and nested pseudos keep their own spaces and commas.
use crate::Error;

pub(super) fn boundaries(text: &str, chars: &str) -> Result<Vec<(usize, char)>, Error> {
    let mut result = Vec::new();
    let mut pending = Vec::new();
    let mut quote = None;
    let mut escape = false;
    let invalid = || Error::new("EQUERYNOSELECTOR", text);
    for (i, ch) in text.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' {
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if q == ch {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            continue;
        }
        if pending.is_empty() && chars.contains(ch) {
            result.push((i, ch));
        }
        match ch {
            '(' => pending.push(')'),
            '[' => pending.push(']'),
            ')' | ']' if pending.pop() != Some(ch) => return Err(invalid()),
            _ => (),
        }
        if pending.len() > 32 {
            return Err(invalid());
        }
    }
    if quote.is_some() || escape || !pending.is_empty() {
        return Err(invalid());
    }
    Ok(result)
}

pub(super) fn split(text: &str) -> Result<Vec<&str>, Error> {
    let mut result = Vec::new();
    let mut start = 0;
    for (end, _) in boundaries(text, ",")? {
        result.push(text[start..end].trim());
        start = end + 1;
    }
    result.push(text[start..].trim());
    Ok(result)
}

pub(super) fn steps(text: &str) -> Result<Vec<(char, &str)>, Error> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut relation = '=';
    for (end, ch) in boundaries(text, " >~\n\t\r")? {
        if start != end {
            result.push((relation, &text[start..end]));
            relation = ' ';
        }
        if !ch.is_whitespace() {
            relation = ch;
        }
        start = end + 1;
    }
    if start == text.len() {
        return Err(Error::new("EQUERYNOSELECTOR", text));
    }
    result.push((relation, &text[start..]));
    Ok(result)
}

pub(super) fn compound(text: &str) -> Result<Vec<&str>, Error> {
    let mut result = Vec::new();
    let mut start = 0;
    for (end, _) in boundaries(text, "#[:.*")? {
        if start < end {
            result.push(&text[start..end]);
        }
        start = end;
    }
    result.push(&text[start..]);
    Ok(result)
}

pub(super) fn unquote(text: &str) -> String {
    let mut chars = text.trim().trim_matches(['\'', '"']).chars();
    let mut result = String::new();
    while let Some(ch) = chars.next() {
        result.push(if ch == '\\' {
            chars.next().unwrap_or(ch)
        } else {
            ch
        });
    }
    result
}
