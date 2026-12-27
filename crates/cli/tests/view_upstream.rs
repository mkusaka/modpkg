//! npm/cli test/lib/commands/view.js and its TAP snapshots.
use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::LazyLock};
static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/view.json")).unwrap());
fn seed(root: &Path, files: &Value) {
    fs::create_dir_all(root).unwrap();
    for (k, v) in files.as_object().into_iter().flatten() {
        if let Some(text) = v.as_str() {
            fs::write(root.join(k), text).unwrap();
        } else {
            seed(&root.join(k), v);
        }
    }
}

fn case(site: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cache = root.join("cache/_cacache");
    for (name, doc) in DATA["packuments"].as_object().unwrap() {
        let bytes = doc.to_string().into_bytes();
        let digest = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let digest = modpkg_ssri::Integrity::parse(&digest.to_string()).unwrap();
        modpkg_cacache::write(&cache, &digest, &bytes).unwrap();
        modpkg_cacache::entry_index::record(
            &cache,
            &format!("https://registry.invalid/{name}"),
            &digest,
            bytes.len(),
        )
        .unwrap();
    }
    for test in DATA["cases"][site].as_array().unwrap() {
        if let Some(key) = test["fixture"].as_str() {
            seed(root, &DATA["projects"][key]);
        }
        let args = test["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(root)
            .args(&args)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_offline", "true")
            .env("npm_config_registry", "https://registry.invalid/");
        if args[0] == "completion" {
            command.env("COMP_CWORD", (args.len() - 3).to_string());
        }
        let out = command.output().unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            out.status.success(),
            test["errors"].is_null(),
            "{args:?} {stderr} {stdout}"
        );
        if let Some(errors) = test["errors"].as_array() {
            for s in errors {
                assert!(stderr.contains(s.as_str().unwrap()), "{stderr} missing {s}");
            }
            continue;
        }
        if let Some(warn) = test["warn"].as_str() {
            assert!(stderr.contains(warn), "{stderr}");
        }
        if let Some(text) = test["contains"].as_str() {
            assert!(stdout.contains(text), "{stdout}");
        } else if let Some(expected) = test["expected"].as_str() {
            let text = stdout
                .trim_end_matches(['\r', '\n'])
                .split('\n')
                .map(|s| {
                    if let Some(rest) = s.strip_prefix("published ")
                        && let Some((_, tail)) = rest.split_once(" ago")
                    {
                        return format!("published {{TIME}} ago{tail}");
                    }
                    s.to_owned()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(text, expected, "{args:?}");
        } else {
            let actual: Value = serde_json::from_str(&stdout).unwrap();
            if let Some(subset) = test["subset"].as_object() {
                assert_eq!(actual.as_array().unwrap().len(), 1);
                for (k, v) in subset {
                    assert_eq!(actual[0][k], *v);
                }
            } else {
                assert_eq!(actual, test["expected"], "{args:?}");
            }
        }
    }
}
#[test]
fn view_427_deprecated_package_with_license_bugs_repository_and_other_fields() {
    case("427");
}

#[test]
fn view_433_deprecated_package_with_unicode() {
    case("433");
}

#[test]
fn view_439_package_with_more_than_25_deps() {
    case("439");
}

#[test]
fn view_445_package_with_maintainers_info_as_object() {
    case("445");
}

#[test]
fn view_451_package_with_homepage() {
    case("451");
}

#[test]
fn view_457_package_with_invalid_version() {
    case("457");
}

#[test]
fn view_463_package_with_no_versions() {
    case("463");
}

#[test]
fn view_469_package_with_no_repo_or_homepage() {
    case("469");
}

#[test]
fn view_475_package_with_semver_range() {
    case("475");
}

#[test]
fn view_481_package_with_no_modified_time() {
    case("481");
}

#[test]
fn view_487_package_with_json_and_semver_range() {
    case("487");
}

#[test]
fn view_493_package_with_json_and_single_match_semver_range_preserves_array_output() {
    case("493");
}

#[test]
fn view_510_package_field_with_json_and_single_match_semver_range_preserves_array_output() {
    case("510");
}

#[test]
fn view_516_package_with_npmuser_trustedpublisher_shows_cleaned_up_property_with_json() {
    case("516");
}

#[test]
fn view_522_package_with_json_and_no_versions() {
    case("522");
}

#[test]
fn view_528_package_with_json_and_single_string_arg() {
    case("528");
}

#[test]
fn view_534_package_with_json_and_array_valued_field() {
    case("534");
}

#[test]
fn view_544_package_with_json_and_array_valued_field_from_multiple_matches() {
    case("544");
}

#[test]
fn view_638_package_field_access_shapes() {
    case("638");
}

#[test]
fn view_647_full_json() {
    case("647");
}

#[test]
fn view_653_json_and_versions_arg() {
    case("653");
}

#[test]
fn view_660_no_json_and_versions_arg() {
    case("660");
}

#[test]
fn view_675_specific_version() {
    case("675");
}

#[test]
fn view_681_non_specific_version() {
    case("681");
}

#[test]
fn view_698_readme() {
    case("698");
}

#[test]
fn view_703_several_fields() {
    case("703");
}

#[test]
fn view_708_several_fields_with_several_versions() {
    case("708");
}

#[test]
fn view_713_nested_field_with_brackets() {
    case("713");
}

#[test]
fn view_718_maintainers_with_email() {
    case("718");
}

#[test]
fn view_723_maintainers_with_url() {
    case("723");
}

#[test]
fn view_728_unknown_nested_field() {
    case("728");
}

#[test]
fn view_733_array_field_1_element() {
    case("733");
}

#[test]
fn view_738_array_field_2_elements() {
    case("738");
}

#[test]
fn view_743_fields_with_empty_values() {
    case("743");
}

#[test]
fn view_749_throw_error_if_global_mode() {
    case("749");
}

#[test]
fn view_757_throw_enoent_error_if_package_json_missing() {
    case("757");
}

#[test]
fn view_765_throw_error_if_package_json_has_no_name() {
    case("765");
}

#[test]
fn view_777_throws_when_unpublished() {
    case("777");
}

#[test]
fn view_785_throws_when_version_not_matched() {
    case("785");
}

#[test]
fn view_841_all_workspaces() {
    case("841");
}

#[test]
fn view_850_one_specific_workspace() {
    case("850");
}

#[test]
fn view_859_all_workspaces_json() {
    case("859");
}

#[test]
fn view_868_all_workspaces_single_field() {
    case("868");
}

#[test]
fn view_877_all_workspaces_nonexistent_field() {
    case("877");
}

#[test]
fn view_886_all_workspaces_nonexistent_field_json() {
    case("886");
}

#[test]
fn view_895_all_workspaces_single_field_json() {
    case("895");
}

#[test]
fn view_904_all_workspaces_array_field_json() {
    case("904");
}

#[test]
fn view_916_single_workspace_json() {
    case("916");
}

#[test]
fn view_925_remote_package_name() {
    case("925");
}

#[test]
fn view_986_completion() {
    case("986");
}

#[test]
fn view_994_no_package_completion() {
    case("994");
}

#[test]
fn view_1007_allow_git_none() {
    case("1007");
}
