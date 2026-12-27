//! Shared, deterministic input for the two semver benchmark binaries.
use modpkg_node_semver::{Options, Range, SemVer, satisfies_with};
use std::hint::black_box;

type Predicate = fn(&str, &str, Options) -> bool;

const STABLE: &[&str] = &[
    "0.9.0", "1.0.0", "1.2.2", "1.2.3", "1.2.4", "1.3.0", "1.99.0", "2.0.0",
];
const PRE: &[&str] = &[
    "1.2.3-rc.0",
    "1.2.3-rc.2",
    "1.2.3",
    "1.2.4-beta.0",
    "1.3.0-rc.1",
    "1.3.0",
    "2.0.0-alpha",
    "2.0.0",
];
const CHECKS: usize = 65_536;

fn constructed(version: &str, spec: &str, options: Options) -> bool {
    let version = SemVer::parse_with(version, options).unwrap();
    Range::parse_with(spec, options).unwrap().test(&version)
}

struct Case {
    name: &'static str,
    versions: &'static [&'static str],
    specs: &'static [&'static str],
    options: Options,
    matches: usize,
}

impl Case {
    fn batch(&self, predicate: Predicate, repeats: usize) -> usize {
        let mut matches = 0;
        for _ in 0..repeats {
            for &v in self.versions {
                for &s in self.specs {
                    matches += usize::from(predicate(
                        black_box(v),
                        black_box(s),
                        black_box(self.options),
                    ));
                }
            }
        }
        black_box(matches)
    }
}

pub struct Sample {
    pub case: &'static str,
    pub method: &'static str,
    pub round: usize,
    pub checks: usize,
}

pub fn compare(rounds: usize, mut measure: impl FnMut(Sample, &dyn Fn() -> usize) -> usize) {
    let options = Options::default();
    let cases = [
        Case {
            name: "caret",
            matches: 32_768,
            versions: STABLE,
            specs: &["^1.2.3"],
            options,
        },
        Case {
            name: "comparators",
            matches: 32_768,
            versions: STABLE,
            specs: &[">=1.2.3 <2.0.0"],
            options,
        },
        Case {
            name: "rotating",
            matches: 32_768,
            versions: STABLE,
            specs: &["^1.2.3", "~1.2", "1.x", ">=1.3.0"],
            options,
        },
        Case {
            name: "prerelease",
            matches: 49_152,
            versions: PRE,
            specs: &[">=1.2.3-rc.1 <2.0.0"],
            options: Options {
                include_prerelease: true,
                ..options
            },
        },
        Case {
            name: "union",
            matches: 24_576,
            versions: STABLE,
            specs: &["^0.9.0 || ^1.3.0"],
            options,
        },
    ];
    for case in cases {
        let size = case.versions.len() * case.specs.len();
        assert_eq!(CHECKS % size, 0);
        let repeats = CHECKS / size;
        let mut expected = 0;
        for &v in case.versions {
            for &s in case.specs {
                let accepted = constructed(v, s, case.options);
                assert_eq!(accepted, satisfies_with(v, s, case.options), "{v} {s}");
                expected += usize::from(accepted);
            }
        }
        // Independently checked with npm/node-semver 7.8.6.
        assert_eq!(expected * repeats, case.matches, "{}", case.name);
        let mut methods: [(&str, Predicate); 2] =
            [("range", constructed), ("predicate", satisfies_with)];
        for round in 1..=rounds {
            for (method, predicate) in methods {
                // Populate this path's thread-local cache outside the measurement.
                assert_eq!(case.batch(predicate, 32), expected * 32);
                let sample = Sample {
                    case: case.name,
                    method,
                    round,
                    checks: CHECKS,
                };
                let result = measure(sample, &|| case.batch(predicate, repeats));
                assert_eq!(result, expected * repeats, "{} {method}", case.name);
            }
            methods.reverse();
        }
    }
}
