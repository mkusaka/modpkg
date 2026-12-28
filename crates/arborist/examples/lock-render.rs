//! Render one input with the three reference formats used by lock-render.cjs.
use modpkg_arborist::Shrinkwrap;
use std::io::{self, Read};

fn main() {
    let mut bytes = Vec::new();
    io::stdin().read_to_end(&mut bytes).unwrap();
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let Ok(value) = serde_json::from_slice(bytes) else {
        println!("null");
        return;
    };
    // These incomplete references select formatting without triggering
    // unchanged-lock preservation for any valid JSON input.
    let formats = ["", "{\r\n\t\"x\":", "\u{feff}{\r\n  \"x\":"];
    let results = formats.map(|text| Shrinkwrap::render(&value, text.as_bytes()).unwrap());
    println!("{}", serde_json::to_string(&results).unwrap());
}
