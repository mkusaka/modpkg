//! npm/node-semver functions/parse.js and functions/valid.js.
use crate::{Options, SemVer};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug)]
pub enum VersionInput<'a> {
    Text(&'a str),
    Parsed(&'a SemVer),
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
impl From<bool> for Options {
    fn from(loose: bool) -> Self {
        Self {
            loose,
            ..Self::default()
        }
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
