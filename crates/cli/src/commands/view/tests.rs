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
