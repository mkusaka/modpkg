//! Native port of npm/node-semver. See LICENSE and package.metadata.upstream.
/// The legacy preload entry point exports the same API.
pub use crate as preload;
pub use internal::constants::{
    MAX_LENGTH, MAX_SAFE_BUILD_LENGTH, MAX_SAFE_COMPONENT_LENGTH, MAX_SAFE_INTEGER, RELEASE_TYPES,
    SEMVER_SPEC_VERSION, WHITESPACE_CHARACTERS,
};
pub use internal::debug::debug;
pub use internal::identifiers::{compare_identifiers, rcompare_identifiers};
pub use internal::parse_options::ParsedOptions;
pub use internal::re::{
    CARET_TRIM_REPLACE, COMPARATOR_TRIM_REPLACE, Pattern, RE, SAFE_RE, SAFE_SRC, SRC,
    TILDE_TRIM_REPLACE, TOKENS,
};
pub use internal::trim_comparator_whitespace::trim_comparator_whitespace;
mod internal {
    pub(crate) mod constants;
    pub(crate) mod debug;
    pub(crate) mod identifiers;
    pub(crate) mod lrucache;
    pub(crate) mod parse_options;
    pub(crate) mod re;
    pub(crate) mod trim_comparator_whitespace;
}
pub mod classes {
    pub mod comparator;
    pub mod range;
    pub mod raw_semver;
    pub mod semver;

    pub use comparator::Comparator;
    pub use range::Range;
    pub use raw_semver::RawSemVer;
    pub use semver::SemVer;
}
pub use classes::{Comparator, Range, RawSemVer, SemVer, range::RangeInput};
pub mod functions;
pub mod ranges;
pub use functions::*;
pub use ranges::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Options {
    pub loose: bool,
    pub include_prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidVersion,
    InvalidRange,
    InvalidOperator,
    InvalidDirection,
    MissingComparator,
    MissingRange,
    MissingRangeOptions,
    InvalidComparator(String),
    InvalidRangeInput(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::MissingComparator => "a Comparator is required",
            Self::MissingRange => "a Range is required",
            Self::MissingRangeOptions => {
                "Cannot read properties of undefined (reading 'includePrerelease')"
            }
            Self::InvalidComparator(input) => return write!(f, "Invalid comparator: {input}"),
            Self::InvalidRangeInput(input) => return write!(f, "Invalid SemVer Range: {input}"),
            Self::InvalidVersion => "Invalid version",
            Self::InvalidOperator => "Invalid operator",
            Self::InvalidDirection => r#"Must provide a hilo val of "<" or ">""#,
            Self::InvalidRange => "Invalid SemVer range",
        })
    }
}
impl std::error::Error for Error {}
