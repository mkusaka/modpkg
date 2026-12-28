//! npm/cli test/lib/commands/token.js creation cases. Inject a synthetic
//! terminal and registry so these tests never issue credentials.
use super::*;

fn issue(flags: &[&str], expected: Value, response: Value, warning: bool) -> String {
    let args: Vec<_> = flags.iter().map(|s| s.to_string()).collect();
    let (body, rest) = options(&args).unwrap();
    assert!(rest.is_empty());
    let mut warnings = Vec::new();
    let output = create(
        body,
        false,
        false,
        || Ok("test-password".into()),
        |w| warnings.push(w.to_owned()),
        |bytes| {
            let sent: Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(sent, expected);
            Ok(response)
        },
    )
    .unwrap();
    assert_eq!(warnings.len(), usize::from(warning));
    if warning {
        assert!(warnings[0].contains("publish directly to the registry"));
        assert!(warnings[0].contains("read-write-stage-only"));
        assert!(warnings[0].contains("https://gh.io/bypass-2fa-tokens-no-longer-publish"));
    }
    output
}

fn basic(access: &str) {
    let output = issue(
        &["--name", "test-token"],
        json!({"name":"test-token","password":"test-password"}),
        json!({"access":access,"token":"n3wt0k3n"}),
        false,
    );
    assert_eq!(output, "Created token n3wt0k3n");
}

#[test]
fn defaults() {
    basic("publish");
}

#[test]
fn read_only_access() {
    basic("read-only");
}

#[test]
fn extra_attributes() {
    let output = issue(
        &[
            "--name=extras-token",
            "--bypass-2fa",
            "--cidr=10.0.0.0/8",
            "--cidr=192.168.1.0/24",
            "--expires=1000",
            "--orgs=@npmcli",
            "--orgs-permission=read-write",
            "--packages=@npmcli/test-package",
            "--packages-and-scopes-permission=read-only",
            "--packages-all",
            "--scopes=@npmcli",
            "--token-description=test token",
        ],
        json!({
            "name":"extras-token","password":"test-password","bypass_2fa":true,
            "cidr_whitelist":["10.0.0.0/8","192.168.1.0/24"],"expires":1000,
            "orgs":["@npmcli"],"orgs_permission":"read-write","packages":["@npmcli/test-package"],
            "packages_and_scopes_permission":"read-only","packages_all":true,
            "scopes":["@npmcli"],"description":"test token"
        }),
        json!({"token":"n3wt0k3n","cidr_whitelist":["10.0.0.0/8","192.168.1.0/24"],
            "expires":"2030-01-01T00:00:00.000Z"}),
        false,
    );
    assert_eq!(
        output,
        "Created token n3wt0k3n\nwith IP whitelist: 10.0.0.0/8,192.168.1.0/24\nexpires: 2030-01-01T00:00:00.000Z"
    );
}

#[test]
fn response_never_reflects_password_or_private_key() {
    for json in [true, false] {
        let output = create(
            json!({"name":"test-token"}),
            json,
            !json,
            || Ok("test-password".into()),
            |_| panic!(),
            |_| {
                Ok(json!({
                    "token":"issued-once","key":"private-key","password":"test-password",
                    "name":"test-password","updated":"do-not-print"
                }))
            },
        )
        .unwrap();
        if json {
            assert_eq!(
                serde_json::from_str::<Value>(&output).unwrap(),
                json!({"token":"issued-once"})
            );
        } else {
            assert_eq!(output, "token\tissued-once");
        }
    }
}

#[test]
fn stage_only() {
    let output = issue(
        &[
            "--name=stage-only-token",
            "--packages-and-scopes-permission=read-write-stage-only",
        ],
        json!({"name":"stage-only-token","password":"test-password","packages_and_scopes_permission":"read-write-stage-only"}),
        json!({"token":"n3wt0k3n"}),
        false,
    );
    assert_eq!(output, "Created token n3wt0k3n");
}

#[test]
fn direct_publish() {
    let output = issue(
        &[
            "--name=rw-token",
            "--packages-and-scopes-permission=read-write",
        ],
        json!({"name":"rw-token","password":"test-password","packages_and_scopes_permission":"read-write"}),
        json!({"token":"n3wt0k3n"}),
        true,
    );
    assert_eq!(output, "Created token n3wt0k3n");
}

#[test]
fn bypass_alone() {
    let output = issue(
        &["--name=bypass-token", "--bypass-2fa"],
        json!({"name":"bypass-token","password":"test-password","bypass_2fa":true}),
        json!({"token":"n3wt0k3n"}),
        false,
    );
    assert_eq!(output, "Created token n3wt0k3n");
}

#[test]
fn direct_publish_with_bypass() {
    let output = issue(
        &[
            "--name=rw-bypass-token",
            "--packages-and-scopes-permission=read-write",
            "--bypass-2fa",
        ],
        json!({"name":"rw-bypass-token","password":"test-password","packages_and_scopes_permission":"read-write","bypass_2fa":true}),
        json!({"token":"n3wt0k3n"}),
        true,
    );
    assert_eq!(output, "Created token n3wt0k3n");
}

// npm/cli token.js:376,413. Check the entire response after filtering
// the echoed password and unrecognized fields at the CLI boundary.
fn recorded_creation(json: bool, access: &str) -> String {
    create(
        json!({"name":"test-token"}),
        json,
        !json,
        || Ok("test-password".into()),
        |_| panic!(),
        |bytes| {
            assert_eq!(
                serde_json::from_slice::<Value>(bytes).unwrap(),
                json!({"name":"test-token","password":"test-password"})
            );
            let mut result = json!({
                "id":"0xdeadbeef", "token":"n3wt0k3n",
                "created":"2025-01-02T03:04:05.000Z", "access":access,
                "name":"test-token", "password":"test-password"
            });
            if json {
                result["other"] = json!("attr");
            }
            Ok(result)
        },
    )
    .unwrap()
}

#[test]
fn json_creation_filters_echoed_fields() {
    let output = recorded_creation(true, "read-only");
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap(),
        json!({
            "id":"0xdeadbeef", "token":"n3wt0k3n",
            "created":"2025-01-02T03:04:05.000Z", "access":"read-only",
            "name":"test-token"
        })
    );
}

#[test]
fn parseable_creation_preserves_public_field_order() {
    assert_eq!(
        recorded_creation(false, "publish"),
        "id\t0xdeadbeef\ntoken\tn3wt0k3n\ncreated\t2025-01-02T03:04:05.000Z\n\
         access\tpublish\nname\ttest-token"
    );
}
