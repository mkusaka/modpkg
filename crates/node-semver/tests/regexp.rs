//! npm/node-semver test/internal/re.js:7, pinned at 10745038 (ISC).
//! Check the exported Rust descriptors with the ECMAScript engine in tests.
//! The native range parser never starts a JavaScript process.
use modpkg_node_semver::{Pattern, RE, SAFE_RE, SAFE_SRC, SRC, TOKENS};
use std::{
    io::Write,
    process::{Command, Stdio},
};

const CHECK: &str = r#"
const assert = require('node:assert/strict')
const rows = require('node:fs').readFileSync(0, 'utf8').trimEnd().split('\n')
assert.equal(rows.length, 43)
for (const row of rows) {
  const [name, flags, source, safe] = row.split('\t')
  for (const text of [source, safe]) {
    assert.ok(text.length > 0, name)
    const compiled = new RegExp(text, flags)
    assert.ok(compiled instanceof RegExp, name)
    assert.equal(compiled.flags, flags)
  }
  const bounded = new RegExp(safe, flags)
  assert.ok(!bounded.source.includes('\\s+'), name)
  assert.ok(!bounded.source.includes('\\s*'), name)
}
"#;

#[test]
fn exported_ecmascript_patterns() {
    let mut rows = String::new();
    assert_eq!(TOKENS.len(), 43);
    for (&name, &index) in TOKENS.iter() {
        let pattern: &Pattern = &RE[index];
        assert_eq!(pattern.source, SRC[index]);
        assert_eq!(SAFE_RE[index].source, SAFE_SRC[index]);
        assert_eq!(pattern.global, SAFE_RE[index].global);
        let flags = if pattern.global { "g" } else { "" };
        rows.push_str(&format!(
            "{name}\t{flags}\t{}\t{}\n",
            SRC[index], SAFE_SRC[index]
        ));
    }
    let mut child = Command::new("node")
        .args(["-e", CHECK])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(rows.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}
