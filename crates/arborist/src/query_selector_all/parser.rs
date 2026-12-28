//! Token boundaries for npm dependency selectors. Quoted values, bracket
//! expressions and nested pseudos keep their own spaces and commas.
use crate::Error;
use modpkg_npm_package_arg::Kind;

// Called after a backslash. Scanning and decoding must agree on the
// optional space terminating a short hexadecimal escape. In an ID this
// space is part of the escape, not a descendant combinator.
pub(super) fn escaped_char(
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> Option<char> {
    let mut code = 0;
    let mut digits = 0;
    while digits < 6 {
        let Some(digit) = chars.peek().and_then(|(_, c)| c.to_digit(16)) else {
            break;
        };
        chars.next();
        digits += 1;
        code = code * 16 + digit;
    }
    if digits == 0 {
        return chars.next().map(|(_, c)| c);
    }
    if digits < 6 {
        chars.next_if(|(_, c)| *c == ' ');
    }
    Some(
        char::from_u32(code)
            .filter(|&c| c != '\0')
            .unwrap_or(char::REPLACEMENT_CHARACTER),
    )
}

pub(super) fn boundaries(text: &str, chars: &str) -> Result<Vec<(usize, char)>, Error> {
    scan(text, chars, false)
}

fn scan(text: &str, chars: &str, selector: bool) -> Result<Vec<(usize, char)>, Error> {
    let mut result = Vec::new();
    let mut pending = Vec::new();
    let mut syntax = None;
    let mut quote = None;
    let mut input = text.char_indices().peekable();
    let invalid = |message: &str| Error::new("EQUERYNOSELECTOR", message);
    while let Some((i, ch)) = input.next() {
        if ch == '\\' {
            escaped_char(&mut input).ok_or_else(|| invalid(text))?;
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
        // postcss-selector-parser validates punctuation before evaluating
        // any branch, even inside :path. Escaped and quoted bytes have
        // already been consumed. Prefer delimiter errors for unclosed input.
        if selector && syntax.is_none() {
            syntax = match (pending.last(), ch) {
                (Some(']'), '!' | ';' | '[') => Some(format!(r#"Unexpected "{ch}" found."#)),
                (_, '!') => {
                    Some(r"Unexpected '!'. Escaping special characters with \ may help.".to_owned())
                }
                (_, ';') => Some("Expected a backslash preceding the semicolon.".to_owned()),
                _ => None,
            };
        }
        if pending.is_empty() && chars.contains(ch) {
            result.push((i, ch));
        }
        match ch {
            '(' => pending.push(')'),
            '[' => pending.push(']'),
            ')' | ']' => match pending.pop() {
                Some(expected) if expected == ch => {}
                Some(']') => return Err(invalid("Expected a closing square bracket.")),
                _ if ch == ']' => return Err(invalid("Expected an opening square bracket.")),
                _ => return Err(invalid("Expected an opening parenthesis.")),
            },
            _ => (),
        }
        if pending.len() > 32 {
            return Err(invalid(text));
        }
    }
    if quote.is_some() {
        return Err(invalid("Unclosed quote"));
    }
    if let Some(next) = pending.last() {
        return Err(invalid(if *next == ']' {
            "Expected a closing square bracket."
        } else {
            "Expected a closing parenthesis."
        }));
    }
    if let Some(message) = syntax {
        return Err(invalid(&message));
    }
    Ok(result)
}

pub(super) fn split(text: &str) -> Result<Vec<&str>, Error> {
    let mut result = Vec::new();
    let mut start = 0;
    for (end, _) in scan(text, ",", true)? {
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
    for (end, ch) in boundaries(text, " >+~\n\t\r")? {
        if start != end {
            result.push((relation, &text[start..end]));
            relation = ' ';
        }
        if !ch.is_whitespace() {
            relation = ch;
        }
        start = end + 1;
    }
    // A pending combinator takes effect only when its right-hand
    // selector runs. An empty selector keeps its initial items.
    if start != text.len() {
        result.push((relation, &text[start..]));
    }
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
    let mut chars = text
        .trim()
        .trim_matches(['\'', '"'])
        .char_indices()
        .peekable();
    let mut result = String::new();
    while let Some((_, ch)) = chars.next() {
        result.push(if ch == '\\' {
            escaped_char(&mut chars).unwrap_or(ch)
        } else {
            ch
        });
    }
    result
}

// Resolve the filter before iterating over candidates. Like npm's AST
// dispatch, an unsupported selector is still an error after an empty match.
pub(super) enum Predicate<'a> {
    Any,
    Root,
    Scope,
    Empty,
    Outdated,
    Private,
    Extraneous,
    Link,
    Deduped,
    Overridden,
    Has,
    Invalid,
    Workspace,
    Bundled,
    Prod,
    EdgeType,
    Semver(super::attribute::SemverFilter<'a>),
    Attr(super::attribute::AttributeMatcher<'a>),
    Type(Kind),
    Registry,
    UnknownType,
    Id(String),
}

impl<'a> Predicate<'a> {
    // @npmcli/query fixupTypes reads the first AST node's value from
    // the first argument. It does not lowercase names or unquote strings.
    fn request_type(args: &str) -> Result<Self, Error> {
        let first = split(args)?[0];
        if first.is_empty() {
            return Ok(Self::Any);
        }
        let Some(&(_, step)) = steps(first)?.first() else {
            return Ok(Self::UnknownType);
        };
        let token = compound(step)?[0];
        let value = if let Some(attr) = token.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            attr.split_once('=')
                .map_or_else(String::new, |(_, v)| unquote(v))
        } else if token.starts_with(['"', '\'']) {
            return Ok(Self::UnknownType);
        } else {
            unquote(token.strip_prefix(['#', '.']).unwrap_or(token))
        };
        Ok(match value.as_str() {
            "" => Self::Any,
            "registry" => Self::Registry,
            "version" => Self::Type(Kind::Version),
            "range" => Self::Type(Kind::Range),
            "tag" => Self::Type(Kind::Tag),
            "alias" => Self::Type(Kind::Alias),
            "remote" => Self::Type(Kind::Remote),
            "directory" => Self::Type(Kind::Directory),
            "file" => Self::Type(Kind::File),
            "git" => Self::Type(Kind::Git),
            _ => Self::UnknownType,
        })
    }

    pub(super) fn parse(key: &str, args: &'a str, token: &'a str) -> Result<Self, Error> {
        Ok(match key {
            "*" => Self::Any,
            ":root" => Self::Root,
            ":scope" => Self::Scope,
            ":empty" => Self::Empty,
            ":outdated" => Self::Outdated,
            ":private" => Self::Private,
            ":extraneous" => Self::Extraneous,
            ":link" => Self::Link,
            ":deduped" => Self::Deduped,
            ":overridden" => Self::Overridden,
            ":has" => Self::Has,
            ":invalid" => Self::Invalid,
            ".workspace" => Self::Workspace,
            ".bundled" => Self::Bundled,
            ".prod" => Self::Prod,
            ".dev" | ".optional" | ".peer" => Self::EdgeType,
            ":semver" => Self::Semver(super::attribute::SemverFilter::parse(args)?),
            ":attr" => Self::Attr(super::attribute::AttributeMatcher::parse(token)?),
            ":type" => Self::request_type(args)?,
            k if k.starts_with('[') => {
                Self::Attr(super::attribute::AttributeMatcher::parse(token)?)
            }
            k if k.starts_with('#') => Self::Id(unquote(&k[1..])),
            k if k.starts_with(':') => {
                return Err(Error::new(
                    "EQUERYNOPSEUDO",
                    format!("`{k}` is not a supported pseudo selector."),
                ))
            }
            k if k.starts_with('.') => {
                return Err(Error::new(
                    "EQUERYNODEPTYPE",
                    format!("`{k}` is not a supported dependency type."),
                ))
            }
            _ => {
                return Err(Error::new(
                    "EQUERYNOSELECTOR",
                    "`tag` is not a supported selector.",
                ))
            }
        })
    }
}
