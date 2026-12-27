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
