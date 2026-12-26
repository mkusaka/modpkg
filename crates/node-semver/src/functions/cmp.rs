use crate::{Error, Options, SemVer, compare};
use std::cmp::Ordering;
pub fn cmp(a: &str, op: &str, b: &str) -> Result<bool, Error> {
    cmp_with(a, op, b, Options::default())
}
pub fn cmp_with(a: &str, op: &str, b: &str, o: Options) -> Result<bool, Error> {
    if op == "===" {
        return Ok(a == b);
    }
    if op == "!==" {
        return Ok(a != b);
    }
    let order = SemVer::parse_with(a, o)?.cmp(&SemVer::parse_with(b, o)?);
    Ok(match op {
        "" | "=" | "==" => order.is_eq(),
        "!=" => !order.is_eq(),
        ">" => order.is_gt(),
        ">=" => order.is_ge(),
        "<" => order.is_lt(),
        "<=" => order.is_le(),
        _ => return Err(Error::InvalidOperator),
    })
}
pub fn compare_loose(a: &str, b: &str) -> Result<Ordering, Error> {
    let o = Options {
        loose: true,
        include_prerelease: false,
    };
    Ok(SemVer::parse_with(a, o)?.cmp(&SemVer::parse_with(b, o)?))
}
pub fn compare_build(a: &str, b: &str) -> Result<Ordering, Error> {
    Ok(SemVer::parse(a)?.compare_build(&SemVer::parse(b)?))
}
pub fn rcompare(a: &str, b: &str) -> Result<Ordering, Error> {
    compare(b, a)
}
fn sorted<'a>(list: &[&'a str], reverse: bool) -> Result<Vec<&'a str>, Error> {
    let mut pairs = list
        .iter()
        .map(|&s| SemVer::parse(s).map(|v| (v, s)))
        .collect::<Result<Vec<_>, _>>()?;
    pairs.sort_by(|a, b| {
        if reverse {
            b.0.compare_build(&a.0)
        } else {
            a.0.compare_build(&b.0)
        }
    });
    Ok(pairs.into_iter().map(|(_, s)| s).collect())
}
pub fn sort<'a>(list: &[&'a str]) -> Result<Vec<&'a str>, Error> {
    sorted(list, false)
}
pub fn rsort<'a>(list: &[&'a str]) -> Result<Vec<&'a str>, Error> {
    sorted(list, true)
}
pub fn eq(a: &str, b: &str) -> Result<bool, Error> {
    cmp(a, "=", b)
}
pub fn neq(a: &str, b: &str) -> Result<bool, Error> {
    cmp(a, "!=", b)
}
pub fn gt(a: &str, b: &str) -> Result<bool, Error> {
    cmp(a, ">", b)
}
pub fn gte(a: &str, b: &str) -> Result<bool, Error> {
    cmp(a, ">=", b)
}
pub fn lt(a: &str, b: &str) -> Result<bool, Error> {
    cmp(a, "<", b)
}
pub fn lte(a: &str, b: &str) -> Result<bool, Error> {
    cmp(a, "<=", b)
}
