//! npm/node-semver functions/parse.js and functions/valid.js.
use crate::{Options, SemVer};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug)]
pub enum VersionInput<'a> {
    Text(&'a str),
    Parsed(&'a SemVer),
}

impl<'a> VersionInput<'a> {
    // new SemVer(version, options) reparses an object when options differ.
    // functions/parse.js intentionally keeps an existing object instead.
    pub(crate) fn construct(self, options: Options) -> Result<Cow<'a, SemVer>, crate::Error> {
        match self {
            Self::Parsed(v) => SemVer::from_version(v, options),
            Self::Text(s) => SemVer::parse_with(s, options).map(Cow::Owned),
        }
    }

    pub(crate) fn strict_text(self) -> Cow<'a, str> {
        match self {
            Self::Parsed(v) => Cow::Owned(v.to_string()),
            Self::Text(s) => Cow::Borrowed(s),
        }
    }
}

impl<'a> From<&'a str> for VersionInput<'a> {
    fn from(raw: &'a str) -> Self {
        Self::Text(raw)
    }
}
impl<'a> From<&'a String> for VersionInput<'a> {
    fn from(raw: &'a String) -> Self {
        Self::Text(raw)
    }
}
impl<'a> From<&'a SemVer> for VersionInput<'a> {
    fn from(value: &'a SemVer) -> Self {
        Self::Parsed(value)
    }
}
pub fn parse<'a>(input: impl Into<VersionInput<'a>>) -> Option<Cow<'a, SemVer>> {
    parse_with(input, Options::default())
}
/// Parsed objects retain their identity. Use SemVer::parse_with for typed errors.
pub fn parse_with<'a>(
    input: impl Into<VersionInput<'a>>,
    options: impl Into<Options>,
) -> Option<Cow<'a, SemVer>> {
    match input.into() {
        VersionInput::Parsed(v) => Some(Cow::Borrowed(v)),
        VersionInput::Text(raw) => SemVer::parse_with(raw, options.into()).ok().map(Cow::Owned),
    }
}
pub fn valid_with<'a>(
    input: impl Into<VersionInput<'a>>,
    options: impl Into<Options>,
) -> Option<String> {
    parse_with(input, options).map(|v| v.to_string())
}
