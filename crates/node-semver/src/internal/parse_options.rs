//! Legacy JavaScript flags passed to node-semver as the options argument.
use crate::Options;
impl From<bool> for Options {
    fn from(loose: bool) -> Self {
        Self {
            loose,
            ..Self::default()
        }
    }
}
impl From<i32> for Options {
    fn from(n: i32) -> Self {
        Self::from(n != 0)
    }
}
impl From<f64> for Options {
    fn from(n: f64) -> Self {
        Self::from(n != 0.0 && !n.is_nan())
    }
}
impl From<&str> for Options {
    fn from(text: &str) -> Self {
        Self::from(!text.is_empty())
    }
}
impl From<Option<Options>> for Options {
    fn from(value: Option<Options>) -> Self {
        value.unwrap_or_default()
    }
}

/// Preserve the original options object, including fields unknown to the
/// range parser. Only convert object fields when a consumer needs flags.
#[derive(Debug, PartialEq, Eq)]
pub enum ParsedOptions<'a, T: ?Sized> {
    Flags(Options),
    Object(&'a T),
}

impl<'a, T: ?Sized> ParsedOptions<'a, T> {
    pub fn object(value: &'a T) -> Self {
        Self::Object(value)
    }

    pub fn flags(value: impl Into<Options>) -> Self {
        Self::Flags(value.into())
    }

    pub fn resolve(self, project: impl FnOnce(&T) -> Options) -> Options {
        match self {
            Self::Flags(options) => options,
            Self::Object(original) => project(original),
        }
    }
}
