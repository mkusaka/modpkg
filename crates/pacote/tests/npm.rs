//! Pinned pacote test/util/npm.js and its two promise-spawn snapshots.
use modpkg_pacote::npm::{Completion, Invocation};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

fn capture(command: &mut Command) -> std::io::Result<Completion> {
    let args: Vec<_> = command.get_args().map(|s| s.to_str().unwrap()).collect();
    let env: BTreeMap<_, _> = command
        .get_envs()
        .map(|(key, value)| (key.to_str().unwrap(), value.unwrap().to_str().unwrap()))
        .collect();
    let options = json!({"cwd": command.get_current_dir().unwrap(), "env": env});
    let program = command.get_program().to_str().unwrap();
    Ok(Completion {
        stdout: json!([program, args, options]).to_string().into_bytes(),
        ..Completion::default()
    })
}

#[test]
fn do_the_things() {
    let env = BTreeMap::from([("environmental".into(), "variables".into())]);
    let script = "/path/to/npm/bin/npm-cli.js";
    let native = "/path/to/npm";
    for (bin, cmd, args) in [
        (script, "{NODE}", vec![script, "flerb"]),
        (native, native, vec!["flerb"]),
    ] {
        let invocation = Invocation {
            node: "{NODE}",
            bin,
            args: &["flerb"],
            cwd: Path::new("/cwd"),
            env: &env,
            message: "oopsie",
        };
        let result = invocation.run_with(capture).unwrap();
        assert_eq!(result.cmd, cmd);
        assert_eq!(result.args, args);
        assert_eq!(result.message, "oopsie");
        assert_eq!(result.completion.code, None);
        assert_eq!(result.completion.signal, None);
        assert!(result.completion.stderr.is_empty());
        let stdout: Value = serde_json::from_slice(&result.completion.stdout).unwrap();
        assert_eq!(
            stdout,
            json!([cmd, args, {"cwd": "/cwd", "env": {"environmental": "variables"}}])
        );
    }
}
