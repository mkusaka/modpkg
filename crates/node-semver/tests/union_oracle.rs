//! Union regression oracle from npm/node-semver 10745038c12c6f98e0079b3f28365f28bf74f8e2.
//! The predicate streams groups, whereas Range materializes and simplifies the union.

use modpkg_node_semver::{Options, Range, SemVer, satisfies_with};

const VERSIONS: &[&str] = &[
    "0.0.0-0",
    "0.0.0",
    "0.1.0",
    "1.0.0-alpha.1",
    "1.0.0",
    "1.2.3-pre.0",
    "1.2.3",
    "2.0.0-rc.1",
    "2.0.0",
    "3.0.1",
    "v1.2.3",
    "01.02.03",
    "invalid",
];

// Generated with node-semver. Column i uses the following JavaScript:
// const opts = { loose: !!(i & 2), includePrerelease: !!(i & 1) }
// let mask = semver.validRange(spec, opts) === null ? 0 : 0x8000
// VERSIONS.forEach((v, j) => { if (semver.satisfies(v, spec, opts)) mask |= 1 << j })
// The high bit distinguishes null sets (valid but impossible) from invalid ranges.
#[rustfmt::skip]
const UNIONS: &[(&str, [u16; 4])] = &[
    ("* || 1.0.0-alpha.1", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("1.0.0-alpha.1 || *", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("1.0.0-alpha.1 || x || 2.0.0-rc.1", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("1.0.0-alpha.1 || >=0.0.0", [0x8756, 0x87fe, 0x8f56, 0x8ffe]),
    ("1.0.0-alpha.1 || >=0.0.0-0", [0x875f, 0x87ff, 0x8f5f, 0x8fff]),
    ("1.0.0-alpha.1 ||", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("|| 2.0.0-rc.1", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("1 || || 2", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("||", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("* || *", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("* >=1.0.0 || 0.1.0", [0x8754, 0x87f4, 0x8f54, 0x8ff4]),
    ("1 || 2", [0x8550, 0x85f8, 0x8d50, 0x8df8]),
    ("2 || 1", [0x8550, 0x85f8, 0x8d50, 0x8df8]),
    ("^1.0.0 || ~2.0.0", [0x8550, 0x8570, 0x8d50, 0x8d70]),
    ("1.2.x || 2.x", [0x8540, 0x85e0, 0x8d40, 0x8de0]),
    ("1.2.3+foo || 2.0.0-rc.1+bar", [0x84c0, 0x84c0, 0x8cc0, 0x8cc0]),
    ("1.0.0 - 1.2.3 || >=3.0.0", [0x8650, 0x8678, 0x8e50, 0x8e78]),
    ("1.0.0-alpha.1 || 2.0.0-rc.1", [0x8088, 0x8088, 0x8088, 0x8088]),
    ("  >=1.0.0-alpha.1   <2.0.0\t||\n 2.0.0-rc.1 ", [0x84d8, 0x84f8, 0x8cd8, 0x8cf8]),
    ("1 || 1 || 1 || 1", [0x8450, 0x8478, 0x8c50, 0x8c78]),
    ("* || invalid", [0x0000, 0x0000, 0x8f56, 0x8fff]),
    ("invalid || *", [0x0000, 0x0000, 0x8f56, 0x8fff]),
    ("invalid || invalid", [0x0000, 0x0000, 0x0000, 0x0000]),
    ("invalid || 1 || invalid", [0x0000, 0x0000, 0x8c50, 0x8c78]),
    ("1 || invalid", [0x0000, 0x0000, 0x8c50, 0x8c78]),
    ("1 || invalid || *", [0x0000, 0x0000, 0x8f56, 0x8fff]),
    ("1 || * || invalid", [0x0000, 0x0000, 0x8f56, 0x8fff]),
    ("1 || invalid || 2", [0x0000, 0x0000, 0x8d50, 0x8df8]),
    ("1 || >=2.0.0 invalid", [0x0000, 0x0000, 0x8f50, 0x8f78]),
    ("1 || 01.02.03", [0x0000, 0x0000, 0x8c50, 0x8c78]),
    ("<0.0.0-0 || 1", [0x8450, 0x8478, 0x8c50, 0x8c78]),
    ("1 || <0.0.0-0", [0x8450, 0x8478, 0x8c50, 0x8c78]),
    ("<0.0.0-0 || <0.0.0-0", [0x8000, 0x8000, 0x8000, 0x8000]),
    ("<0.0.0-0 || invalid", [0x0000, 0x0000, 0x8000, 0x8000]),
    ("<0.0.0-0 || *", [0x8756, 0x87ff, 0x8f56, 0x8fff]),
    ("<0.0.0-0 || 1.0.0-alpha.1 || <0.0.0-0", [0x8008, 0x8008, 0x8008, 0x8008]),
    ("1 || <0.0.0-0 || 2", [0x8550, 0x85f8, 0x8d50, 0x8df8]),
    ("1 || <0.0.0-0 || * || invalid", [0x0000, 0x0000, 0x8f56, 0x8fff]),
    ("<0.0.0-0 || 0.0.0-0", [0x8001, 0x8001, 0x8001, 0x8001]),
    (">1.0.0 <1.0.0 || 2", [0x8100, 0x8180, 0x8100, 0x8180]),
];

#[test]
fn streamed_and_materialized_unions_match_node_semver() {
    for &(spec, masks) in UNIONS {
        for (i, mask) in masks.into_iter().enumerate() {
            let options = Options {
                loose: i & 2 != 0,
                include_prerelease: i & 1 != 0,
            };
            for (j, &version) in VERSIONS.iter().enumerate() {
                let expected = mask & (1 << j) != 0;
                let case = format!("{spec:?}, {version:?}, {options:?}");
                assert_eq!(
                    satisfies_with(version, spec, options),
                    expected,
                    "streaming: {case}"
                );
                let range = Range::parse_with(spec, options);
                assert_eq!(range.is_ok(), mask & 0x8000 != 0, "validity: {case}");
                let matches = range.is_ok_and(|range| {
                    SemVer::parse_with(version, options).is_ok_and(|v| range.test(&v))
                });
                assert_eq!(matches, expected, "materialized: {case}");
            }
        }
    }
}
