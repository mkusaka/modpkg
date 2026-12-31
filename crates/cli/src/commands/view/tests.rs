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
    for (id, name) in [
        (Some(Value::from("published")), "published"),
        (None, "undefined"),
        (Some(Value::Null), "null"),
        (Some(Value::from(5)), "5"),
        (Some(serde_json::json!(["mint"])), "mint"),
    ] {
        let mut pack = serde_json::json!({
            "name": "published",
            "versions": {
                "1.0.0": {"version":"1.0.0+build","author":"old"},
                "v1.0.0": {"version":"1.0.0+build","author":"Ada"},
                "1.0.1": {"version":"1.0.1","author":"Lee"}
            }
        });
        if let Some(id) = id {
            pack["_id"] = id;
        }
        let mut lines = Vec::new();
        let fields = ["author".to_owned()];
        let fetch = |_: &modpkg_config::Config, _: &PackageSpec| Ok(pack);
        let emit = |line| lines.push(line);
        let result = render(&cfg, "alias@1", &fields, false, fetch, emit);
        assert!(result.unwrap().is_none());
        assert_eq!(lines.len(), 2);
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

// npm/cli 7acc3775 test/lib/commands/view.js "several fields with several
// versions", extended with showFields' computed manifest version keys.
#[test]
fn missing_versions_share_an_undefined_key_and_numeric_versions_sort_first() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = [("color".into(), "false".into())].into();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &cli).unwrap();
    let pack = serde_json::json!({
        "_id":"mint","name":"mint",
        "versions":{
            "1.0.0":{"description":"one"},
            "2.0.0":{"version":null,"description":"two"},
            "3.0.0":{"version":7,"description":"three"},
            "4.0.0":{"version":2,"description":"four"},
            "5.0.0":{"description":"five"}
        }
    });
    let mut lines = Vec::new();
    let fields = ["description".to_owned()];
    let fetch = |_: &modpkg_config::Config, _: &PackageSpec| Ok(pack);
    let emit = |line| lines.push(line);
    let result = render(&cfg, "mint@>=1", &fields, false, fetch, emit);
    assert!(result.unwrap().is_none());
    assert_eq!(
        lines,
        [
            "mint@2 'four'",
            "mint@7 'three'",
            "mint@undefined 'five'",
            "mint@null 'two'",
        ]
    );
}

// npm/cli 7acc3775 #getData resolves only truthy dist-tags. An empty
// latest tag is not the empty semver range, which matches every version.
#[test]
fn empty_dist_tag_does_not_select_every_release() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let pack = serde_json::json!({
        "_id":"mint","dist-tags":{"latest":"","beta":""},
        "versions":{"1.0.0":{"name":"mint","version":"1.0.0"}}
    });
    let fields = ["name".to_owned()];
    let rows = select(&cfg, pack.clone(), "latest", &fields, false).unwrap();
    assert!(rows.is_empty());
    let error = select(&cfg, pack, "beta", &fields, false).unwrap_err();
    assert_eq!(error, "E404: mint@beta: No match found for version beta");
}

// npm/cli 7acc3775 lib/commands/view.js #getData passes dist-tags
// directly to semver.satisfies before interpolating a failed lookup.
#[test]
fn non_string_tags_do_not_become_valid_ranges_or_the_latest_fallback() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let fields = ["name".to_owned()];
    let mut pack = json!({
        "_id":"mint","dist-tags":{},
        "versions":{"1.0.0":{"name":"mint","version":"1.0.0"}}
    });
    for (tag, label) in [
        (json!(1), "1"),
        (json!(true), "true"),
        (json!(["1.0.0"]), "1.0.0"),
        (json!(["latest"]), "latest"),
        (json!({}), "[object Object]"),
    ] {
        pack["dist-tags"]["latest"] = tag;
        let err = select(&cfg, pack.clone(), "latest", &fields, false).unwrap_err();
        let expected = format!("E404: mint@{label}: No match found for version {label}");
        assert_eq!(err, expected);
    }
    for tag in [json!(false), json!(0), Value::Null] {
        pack["dist-tags"]["1"] = tag;
        let rows = select(&cfg, pack.clone(), "1", &fields, false).unwrap();
        assert_eq!(rows.len(), 1);
    }
}

// npm/cli 7acc3775 lib/utils/queryable.js getter and view.js #packageOutput:
// an expanded property counts even when undefined, and bypasses array unwrap.
#[test]
fn view_array_expansion_keeps_undefined_labels_and_nested_arrays() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let cli = [("color".into(), "false".into())].into();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &cli).unwrap();
    let fields = ["things.name".to_owned()];
    let check = |items: Value, json| {
        let pack = json!({
            "_id":"mint","dist-tags":{"latest":"1.0.0"},
            "versions":{"1.0.0":{"name":"mint","version":"1.0.0","things":items}}
        });
        let mut lines = Vec::new();
        let fetch = |_: &modpkg_config::Config, _: &PackageSpec| Ok(pack);
        let emit = |line| lines.push(line);
        let result = render(&cfg, "mint", &fields, json, fetch, emit)?;
        Ok::<_, String>((lines, result))
    };
    let mixed = json!([{"name":"a"},{}]);
    assert_eq!(
        check(mixed.clone(), false).unwrap().0,
        ["things[0].name = 'a'", "things[1].name = undefined"]
    );
    assert_eq!(
        check(mixed, true).unwrap().1,
        Some(json!([{"things[0].name":"a"}]))
    );
    let nested = json!([{"name":["a"]},{"name":[]}]);
    assert_eq!(
        check(nested, false).unwrap().0,
        ["things[0].name = [ 'a' ]", "things[1].name = []"]
    );
    assert_eq!(check(json!([]), true).unwrap().1, Some(json!([{}])));
    assert_eq!(check(json!({}), true).unwrap().1, None);
    assert_eq!(check(json!([{}]), false).unwrap().0, ["undefined"]);
    assert_eq!(check(json!([{}]), true).unwrap().1, Some(json!([null])));
    for json in [true, false] {
        let err = check(json!([null]), json).unwrap_err();
        assert_eq!(err, "Cannot read properties of null (reading 'name')");
    }
}

// npm/cli 7acc3775 lib/utils/queryable.js getter uses direct property
// reads when expanding an array and Object.hasOwn on indexed paths.
#[test]
fn view_distinguishes_array_length_and_indexed_null_properties() {
    use serde_json::json;
    let data = json!({"things":[[1,2],[],"😀",{"length":3},null]});
    let fields = ["things[4].name".to_owned()];
    let error = queryable::view(&data, &fields).unwrap_err();
    assert_eq!(error, "Cannot convert undefined or null to object");
    let fields = ["things.length".to_owned()];
    let data = json!({"things":[[1,2],[],"😀",{"length":3}]});
    let (result, keys) = queryable::view(&data, &fields).unwrap().unwrap();
    let expected = json!({
        "things[0].length":2,"things[1].length":0,
        "things[2].length":2,"things[3].length":3
    });
    assert_eq!(result, expected);
    assert!(keys.values().all(|present| *present));
}

// npm/cli 7acc3775 view.js #getData filters by semver before calling
// showFields, which invokes Object.entries on the selected manifest.
#[test]
fn view_rejects_null_only_for_a_selected_release() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let mut pack = serde_json::json!({
        "_id":5,"name":"app",
        "versions":{"1.0.0":null,"2.0.0":{"name":"app","version":"2.0.0"}}
    });
    let fields = ["name".to_owned()];
    let rows = select(&cfg, pack.clone(), "2", &fields, false).unwrap();
    assert_eq!(rows[0].1["name"], "app");
    let err = select(&cfg, pack.clone(), "1", &fields, false).unwrap_err();
    assert_eq!(err, "Cannot convert undefined or null to object");
    let err = select(&cfg, pack.clone(), "3", &fields, false).unwrap_err();
    assert_eq!(err, "E404: 5@3: No match found for version 3");
    pack["_id"] = "app".into();
    pack["time"] = serde_json::json!({"unpublished":{"time":null}});
    let err = select(&cfg, pack, "1", &fields, false).unwrap_err();
    assert_eq!(err, "E404: app: Unpublished on null");
}

// npm/cli 7acc3775 lib/commands/view.js execWorkspaces buffers each E404
// separately. lib/utils/display.js getJsonBuffer merges the two streams.
#[test]
fn numeric_workspace_results_and_errors_use_independent_json_arrays() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let run = |first: &str, second: &str, value: Value| {
        let mut warnings = Vec::new();
        let mut result = String::new();
        let failed = workspace(
            &cfg,
            [first.to_owned(), second.to_owned()],
            "",
            &["answer".to_owned()],
            true,
            |_, spec| {
                if spec.name.as_deref() == Some(second) {
                    return Err("E404: 404".into());
                }
                Ok(serde_json::json!({
                    "_id":first, "name":first, "dist-tags":{"latest":"1.0.0"},
                    "versions":{"1.0.0":{"name":first,"version":"1.0.0","answer":value}}
                }))
            },
            |diagnostic, text| {
                if diagnostic {
                    warnings.push(text);
                } else {
                    result.push_str(&text);
                }
            },
        )
        .unwrap();
        assert!(failed);
        (serde_json::from_str::<Value>(&result).unwrap(), warnings)
    };
    let (output, warnings) = run("0", "missing", "ok".into());
    assert_eq!(output, serde_json::json!([["ok"]]));
    assert!(warnings.is_empty());
    let (output, warnings) = run("normal", "0", false.into());
    assert_eq!(output["normal"], serde_json::json!([false]));
    assert_eq!(output["error"][0]["code"], "E404");
    assert!(warnings.is_empty());
    let (output, warnings) = run("error", "missing", "ok".into());
    assert_eq!(output["error"]["missing"]["code"], "E404");
    assert_eq!(warnings, ["warn overwriting existing error on json output"]);
}

// npm/cli 7acc3775 lib/commands/view.js #viewPackage and #packageOutput
// pass workspace headers and version labels through display formatting.
#[test]
fn workspace_field_labels_keep_quotes_and_render_terminal_controls() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let mut lines = Vec::new();
    let failed = workspace(
        &cfg,
        ["a'b".to_owned()],
        "@>=1",
        &["version".to_owned()],
        false,
        |_, _| {
            Ok(serde_json::json!({
                "name":"a'b", "_id":"demo\x1b🚀",
                "versions":{
                    "1.0.0":{"name":"a'b","version":"1.0.0"},
                    "2.0.0":{"name":"a'b","version":"2.0.0"}
                }
            }))
        },
        |_, text| lines.push(text),
    )
    .unwrap();
    assert!(!failed);
    assert_eq!(
        lines.join("\n"),
        "a'b@>=1:\ndemo^[🚀@1.0.0 '1.0.0'\ndemo^[🚀@2.0.0 '2.0.0'"
    );
}

// npm/cli 7acc3775 view.js showFields and test/lib/commands/view.js
// "specific field names": release entries override the shared metadata.
#[test]
fn view_exposes_indexed_release_entries_to_fields_and_whole_json() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let pack = serde_json::json!({
        "name":"mint","0":"shared",
        "versions":{"1.0.0":["one","two"],"2.0.0":"abc","3.0.0":true}
    });
    let fields = ["0".to_owned(), "1".to_owned()];
    let rows = select(&cfg, pack.clone(), "1", &fields, false).unwrap();
    assert_eq!(rows[0].1["0"], "one");
    assert_eq!(rows[0].1["1"], "two");
    let rows = select(&cfg, pack.clone(), "2", &[], false).unwrap();
    assert_eq!(rows[0].1["0"], "a");
    assert_eq!(rows[0].1["2"], "c");
    assert_eq!(rows[0].1["name"], "mint");
    let rows = select(&cfg, pack, "3", &fields, false).unwrap();
    assert_eq!(rows[0].1["0"], "shared");
}

// npm/cli 7acc3775 test/lib/commands/view.js "package with semver range".
// #prettyView reads release metadata that fields and JSON never require.
#[test]
fn malformed_pretty_view_metadata_fails_before_emitting_a_partial_release() {
    use serde_json::json;

    let tmp = tempfile::tempdir().unwrap();
    let cfg = modpkg_config::Config::load_with_cli(tmp.path(), &Default::default()).unwrap();
    let mut pack = json!({
        "_id":"mint","name":"mint","dist-tags":{"latest":"1.0.0"},
        "versions":{"1.0.0":{"version":"1.0.0"}}
    });
    let check = |pack: &Value, message: &str| {
        let fetch = |_: &modpkg_config::Config, _: &PackageSpec| Ok(pack.clone());
        let mut lines = Vec::new();
        let error = render(&cfg, "mint@1", &[], false, fetch, |s| lines.push(s)).unwrap_err();
        assert_eq!(error, message);
        assert!(lines.is_empty());
        let value = render(&cfg, "mint@1", &[], true, fetch, |_| {}).unwrap();
        assert!(value.is_some());
    };
    check(
        &pack,
        "Cannot read properties of undefined (reading 'tarball')",
    );
    let version = &mut pack["versions"]["1.0.0"];
    version["dist"] = Value::Null;
    check(&pack, "Cannot read properties of null (reading 'tarball')");
    pack["versions"]["1.0.0"]["dist"] = json!({});
    pack["maintainers"] = "bob".into();
    check(&pack, "packu.maintainers.forEach is not a function");
    pack["keywords"] = "green".into();
    check(&pack, "packu.keywords.map is not a function");
    pack["dist-tags"] = Value::Null;
    check(&pack, "Cannot convert undefined or null to object");
}
