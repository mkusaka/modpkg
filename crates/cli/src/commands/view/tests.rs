//! Remaining npm/cli test/lib/commands/view.js cases that mock pacote.
use super::*;
use std::sync::LazyLock;
static DATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../tests/fixtures/view.json")).unwrap()
});

fn mock_packument(_: &modpkg_config::Config, spec: &PackageSpec) -> Result<Value, String> {
    let name = match spec.kind {
        Kind::Git => {
            assert_eq!(spec.hosted, Some("github"));
            spec.raw.rsplit('/').next().unwrap()
        }
        Kind::Directory => {
            assert_eq!(spec.raw, "./blue");
            "blue"
        }
        _ => spec.name.as_deref().unwrap(),
    };
    match name {
        "unknown-error" => Err("Unknown error".into()),
        "missing-package" => Err("E404: 404".into()),
        _ => Ok(DATA["packuments"][name].clone()),
    }
}

fn case(site: &str) {
    let test = &DATA["mocked"][site];
    let tmp = tempfile::tempdir().unwrap();
    let cli = test["config"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            )
        })
        .collect();
    let config = modpkg_config::Config::load_with_cli(tmp.path(), &cli).unwrap();
    let mut lines = Vec::new();
    if let Some(workspaces) = test["names"].as_array() {
        let fields = test["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        let result = workspace(
            &config,
            workspaces.iter().map(|s| s.as_str().unwrap().to_string()),
            "",
            &fields,
            test["config"]["json"] == true,
            mock_packument,
            |_, s| lines.push(s),
        );
        if test["reject"] == true {
            assert_eq!(
                result.as_ref().map_err(String::as_str),
                Err("Unknown error")
            );
            lines.push(format!("error {}", result.unwrap_err()));
        } else {
            assert!(result.unwrap());
        }
    } else {
        render(
            &config,
            test["pkg"].as_str().unwrap(),
            &[],
            false,
            mock_packument,
            |s| lines.push(s),
        )
        .unwrap();
    }
    let output = lines.join("\n");
    let expected = test["expected"].as_str().unwrap();
    if test["config"]["json"] == true {
        let (warning, json) = output.split_once('{').unwrap();
        let (prefix, body) = expected.split_once('{').unwrap();
        assert_eq!(warning, prefix);
        let parse = |s: &str| serde_json::from_str::<Value>(&format!("{{{s}")).unwrap();
        assert_eq!(parse(json), parse(body));
    } else {
        let normalized = output
            .lines()
            .map(|line| {
                if let Some((_, tail)) = line
                    .strip_prefix("published ")
                    .and_then(|s| s.split_once(" ago"))
                {
                    format!("published {{TIME}} ago{tail}")
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(normalized, expected);
    }
}

#[test]
fn view_419_package_from_git() {
    case("419");
}

#[test]
fn view_1001_allow_git_root_package_with_multiple_dist_tags_and_no_time() {
    case("1001");
}

#[test]
fn view_687_directory() {
    case("687");
}

#[test]
fn view_936_basic() {
    case("936");
}

#[test]
fn view_946_json() {
    case("946");
}

#[test]
fn view_956_json_with_package_named_error() {
    case("956");
}

#[test]
fn view_966_non_404_error_rejects() {
    case("966");
}

#[test]
fn view_975_non_404_error_rejects_with_single_arg() {
    case("975");
}

// npm/cli test/lib/commands/view.js "package with homepage", extended to
// exercise lib/utils/format-bytes.js at decimal ties and unit boundaries.
#[test]
fn unpacked_size_uses_js_to_fixed() {
    for (size, rendered) in [
        (999, "999 B"),
        (1050, "1.1 kB"),
        (1150, "1.1 kB"),
        (1250, "1.3 kB"),
        (1750, "1.8 kB"),
        (999_949, "999.9 kB"),
        (999_950, "1.0 MB"),
        (1_250_000, "1.3 MB"),
        (999_950_000, "1.0 GB"),
        (1_250_000_000, "1.3 GB"),
    ] {
        assert_eq!(format_bytes(size), rendered, "{size}");
    }
}

// npm/cli 7acc3775 test/lib/commands/view.js "several fields with several
// versions". #packageOutput uses the packument id, showFields the manifest.
#[test]
fn multi_version_fields_use_registry_ids_and_manifest_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = [("color".into(), "false".into())].into();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &cli).unwrap();
    for id in [Some("published"), None] {
        let mut pack = serde_json::json!({
            "name": "published",
            "versions": {
                "1.0.0": {"version":"1.0.0+build","author":"old"},
                "v1.0.0": {"version":"1.0.0+build","author":"Ada"},
                "1.0.1": {"version":"1.0.1","author":"Lee"}
            }
        });
        if let Some(id) = id {
            pack["_id"] = id.into();
        }
        let mut lines = Vec::new();
        let fields = ["author".to_owned()];
        let fetch = |_: &modpkg_config::Config, _: &PackageSpec| Ok(pack);
        let emit = |line| lines.push(line);
        let result = render(&cfg, "alias@1", &fields, false, fetch, emit);
        assert!(result.unwrap().is_none());
        assert_eq!(lines.len(), 2);
        let name = id.unwrap_or("undefined");
        assert_eq!(lines[0], format!("{name}@1.0.0+build 'Ada'"));
        assert_eq!(lines[1], format!("{name}@1.0.1 'Lee'"));
    }
}

// npm/cli 7acc3775 lib/commands/view.js cleanData and #prettyView.
#[test]
fn fields_merge_by_manifest_version_but_whole_objects_are_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let pack = serde_json::json!({
        "name":"demo",
        "versions":{
            "1.0.0":{"version":"1.0.0","author":"Ada","description":"first"},
            "v1.0.0":{"version":"1.0.0","description":"second"}
        }
    });
    let fields = ["author".to_owned(), "description".to_owned()];
    let rows = select(&cfg, pack.clone(), "1", &fields, false).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1["author"], "Ada");
    assert_eq!(rows[0].1["description"], "second");
    let rows = select(&cfg, pack.clone(), "1", &[], false).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.get("author").is_none());
    assert_eq!(rows[0].1["description"], "second");
    let pretty = select(&cfg, pack, "1", &[], true).unwrap();
    assert_eq!(pretty.len(), 2);
}
