//! Token boundaries for npm dependency selectors. Quoted values, bracket
//! expressions and nested pseudos keep their own spaces and commas.
use crate::Error;
use modpkg_npm_package_arg::Kind;

pub(super) fn boundaries(text: &str, chars: &str) -> Result<Vec<(usize, char)>, Error> {
    let mut result = Vec::new();
    let mut pending = Vec::new();
    let mut quote = None;
    let mut escape = false;
    let invalid = |message: &str| Error::new("EQUERYNOSELECTOR", message);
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
    if escape {
        return Err(invalid(text));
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
    Attr,
    Type(Kind),
    Registry,
    Never,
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
        let token = compound(steps(first)?[0].1)?[0];
        let value = if let Some(attr) = token.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            attr.split_once('=')
                .map_or_else(String::new, |(_, v)| unquote(v))
        } else if token.starts_with(['"', '\'']) {
            return Ok(Self::Never);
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
            _ => Self::Never,
        })
    }

    pub(super) fn parse(key: &str, args: &'a str) -> Result<Self, Error> {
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
            ":semver" if args.is_empty() => Self::Any,
            ":semver" => Self::Semver(super::attribute::SemverFilter::parse(args)?),
            ":attr" => Self::Attr,
            ":type" => Self::request_type(args)?,
            k if k.starts_with('[') => Self::Attr,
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
