//! Port of npm/node-semver/internal/identifiers.js.
use std::cmp::Ordering;

pub fn compare_identifiers(a: &str, b: &str) -> Ordering {
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (numeric(a), numeric(b)) {
        (true, true) => a
            .parse::<f64>()
            .unwrap()
            .total_cmp(&b.parse::<f64>().unwrap()),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}
pub fn rcompare_identifiers(a: &str, b: &str) -> Ordering {
    compare_identifiers(b, a)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_and_reverse() {
        for (a, b) in [("1", "2"), ("alpha", "beta"), ("0", "beta")] {
            assert_eq!(compare_identifiers(a, b), Ordering::Less);
            assert_eq!(rcompare_identifiers(a, b), Ordering::Greater);
        }
        for x in ["0", "1"] {
            assert_eq!(compare_identifiers(x, x), Ordering::Equal);
            assert_eq!(rcompare_identifiers(x, x), Ordering::Equal);
        }
    }
}
