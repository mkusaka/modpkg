//! Run separately from the allocation probe to avoid timing its counters.
#[path = "support/predicate.rs"]
mod predicate;
use std::time::Instant;

fn main() {
    predicate::compare(8, |sample, batch| {
        let start = Instant::now();
        let matches = batch();
        let nanos = start.elapsed().as_nanos();
        println!(
            r#"{{"case":"{}","method":"{}","round":{},"checks":{},"matches":{},"ns":{},"ns_per_check":{:.3}}}"#,
            sample.case,
            sample.method,
            sample.round,
            sample.checks,
            matches,
            nanos,
            nanos as f64 / sample.checks as f64
        );
        matches
    });
}
