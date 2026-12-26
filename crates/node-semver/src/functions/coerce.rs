use crate::{Options, SemVer};
pub fn coerce(text: &str) -> Option<SemVer> {
    coerce_with(text, Options::default(), false)
}
fn identifier_len(s: &str) -> usize {
    let mut len = 0;
    for part in s.split('.') {
        let n = part
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
            .count();
        if n == 0 {
            break;
        }
        len += n + usize::from(len > 0);
        if n < part.len() {
            break;
        }
    }
    len
}
pub fn coerce_with(text: &str, o: Options, rtl: bool) -> Option<SemVer> {
    let mut result = None;
    let mut prev_end = 0;
    for (i, b) in text.bytes().enumerate() {
        if !b.is_ascii_digit() || (i > 0 && text.as_bytes()[i - 1].is_ascii_digit()) {
            continue;
        }
        let mut end = i;
        let mut core = ["0"; 3];
        for (j, value) in core.iter_mut().enumerate() {
            let pos = if j == 0 {
                end
            } else if text[end..].starts_with('.') {
                end + 1
            } else {
                break;
            };
            let n = text[pos..].bytes().take_while(u8::is_ascii_digit).count();
            if !(1..=16).contains(&n) {
                break;
            }
            end = pos + n;
            *value = &text[pos..end];
        }
        if end == i {
            continue;
        }
        let suffix = end;
        if o.include_prerelease {
            for sign in ['-', '+'] {
                if let Some(rest) = text[end..].strip_prefix(sign) {
                    let n = identifier_len(rest);
                    if n > 0 {
                        end += 1 + n;
                    }
                }
            }
        }
        if end > prev_end {
            result =
                SemVer::parse_with(&format!("{}{}", core.join("."), &text[suffix..end]), o).ok();
            prev_end = end;
        }
        if !rtl || end == text.len() {
            break;
        }
    }
    result
}
