//! npm/cli test/lib/cli/validate-engines.js, using an isolated Node event emitter.
use serde_json::json;
use std::process::Command;

#[test]
fn validate_engines() {
    let output = Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "-e",
            r#"
const validate = require('../../npm/cli/bin/validate-engines.cjs')
const runtime = new (require('events').EventEmitter)()
runtime.version = 'v4.5.6'
const counts = () => ['uncaughtException', 'unhandledRejection'].map(e => runtime.listenerCount(e))
const before = counts()
const metadata = { name: 'npm', version: '1.2.3', engines: { node: '>=0' } }
const result = validate(runtime, metadata, r => r)
const during = counts()
result.off()
console.log(JSON.stringify([before, during, result, counts()]))
"#,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let observed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        observed,
        json!([[0, 0], [1, 1], {
            "node": "v4.5.6",
            "npm": "v1.2.3",
            "engines": ">=0",
            "unsupportedMessage": "npm v1.2.3 does not support Node.js v4.5.6. This version of npm supports the following node versions: `>=0`. You can find the latest version at https://nodejs.org/."
        }, [0, 0]])
    );
}
