//! Preserve serde_json's two-space layout while rendering JS Number values.
use serde_core::Serialize;
use serde_json::ser::{Formatter, PrettyFormatter, Serializer};
use std::io::{self, Write};

/// Format a JSON projection for display. Stored manifests and lockfiles
/// retain their original numeric representation.
pub fn pretty_json<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    let mut output = Vec::new();
    value.serialize(&mut Serializer::with_formatter(
        &mut output,
        JsNumbers(PrettyFormatter::new()),
    ))?;
    String::from_utf8(output).map_err(serde_core::ser::Error::custom)
}

struct JsNumbers(PrettyFormatter<'static>);

impl Formatter for JsNumbers {
    // JSON.parse converts integer literals to binary64 too, including
    // values which serde_json can keep losslessly as i64 or u64.
    fn write_i64<W: Write + ?Sized>(&mut self, w: &mut W, value: i64) -> io::Result<()> {
        self.write_f64(w, value as f64)
    }
    fn write_u64<W: Write + ?Sized>(&mut self, w: &mut W, value: u64) -> io::Result<()> {
        self.write_f64(w, value as f64)
    }
    fn write_f64<W: Write + ?Sized>(&mut self, w: &mut W, value: f64) -> io::Result<()> {
        w.write_all(ryu_js::Buffer::new().format_finite(value).as_bytes())
    }

    fn begin_array<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_array(w)
    }
    fn begin_array_value<W: Write + ?Sized>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }
    fn end_array<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_object<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }
    fn begin_object_key<W: Write + ?Sized>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
    fn end_object<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(w)
    }
}

#[test]
fn numbers_follow_ecmascript_without_rewriting_strings_or_whitespace() {
    for (input, expected) in [
        (serde_json::json!(-0.0), "0"),
        (serde_json::json!(f64::from_bits(1)), "5e-324"),
        (serde_json::json!(f64::MAX), "1.7976931348623157e+308"),
        (serde_json::json!(1e-7), "1e-7"),
        (serde_json::json!(1e-6), "0.000001"),
        (serde_json::json!(1e20), "100000000000000000000"),
        (serde_json::json!(1e21), "1e+21"),
        (serde_json::json!(i64::MIN), "-9223372036854776000"),
        (serde_json::json!(u64::MAX), "18446744073709552000"),
    ] {
        assert_eq!(pretty_json(&input).unwrap(), expected);
    }
    let sample = serde_json::json!({"number":"1e-6","nested":[{},[],1,{"name":"quoted\n\"π\""}]});
    assert_eq!(
        pretty_json(&sample).unwrap(),
        serde_json::to_string_pretty(&sample).unwrap()
    );
}
