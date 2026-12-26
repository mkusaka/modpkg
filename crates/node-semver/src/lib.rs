//! Native port of npm/node-semver. See LICENSE and package.metadata.upstream.
pub use internal::identifiers::{compare_identifiers, rcompare_identifiers};
mod internal {
    pub(crate) mod constants;
    pub(crate) mod identifiers;
    pub(crate) mod lrucache;
}
pub mod classes {
    pub mod comparator;
    pub mod range;
    pub mod semver;
}
pub use classes::{
    comparator::Comparator,
    range::{Range, RangeInput},
    semver::SemVer,
};
pub mod functions;
pub mod ranges;
pub use functions::*;
pub use ranges::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Options {
    pub loose: bool,
    pub include_prerelease: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidVersion,
    InvalidRange,
    InvalidOperator,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidVersion => "Invalid version",
            Self::InvalidOperator => "Invalid operator",
            Self::InvalidRange => "Invalid SemVer range",
        })
    }
}
impl std::error::Error for Error {}
