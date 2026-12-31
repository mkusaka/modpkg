//! Translations of npm/cli workspaces/arborist/test/dep-valid.js.
use modpkg_arborist::{Arborist, Node, Shrinkwrap};
use serde_json::json;

const SHA: &str = "0d7bd85a85fa2571fa532d2fc842ed099b236ad2";

#[test]
fn git_sha1_and_sha256() {
    for sha in [
        SHA,
        "8e3a9b3579ab330238c06b761e7f1b5dc5b4ac6e5a96da4dd2fb3b7411009df8",
    ] {
        let node = Node::new(
            "node_modules/foo",
            json!({"version":"1.2.3","resolved":format!("npm/repo#{sha}")}),
        )
        .unwrap();
        assert!(node.dep_valid(&format!("npm/repo#{sha}")));
        assert!(!node.dep_valid(&format!("npm/repo#9{}", &sha[1..])));
    }
}

#[test]
fn named_ref_from_requestor_in_lock() {
    for (section, old, new, valid) in [
        ("dependencies", "npm/repo#v1.0.0", "npm/repo#v1.0.0", true),
        ("dependencies", "npm/repo#v1.0.0", "npm/repo#v2.0.0", false),
        ("devDependencies", "npm/repo#main", "npm/repo#other", false),
        (
            "optionalDependencies",
            "npm/repo#v1.0.0",
            "npm/repo#v2.0.0",
            false,
        ),
        ("peerDependencies", "npm/repo#main", "npm/repo#other", false),
        ("dependencies", "npm/repo", "npm/repo#v2.0.0", false),
        ("dependencies", "^1.0.0", "npm/repo#v2.0.0", true),
        ("dependencies", "", "npm/repo#v2.0.0", true),
        (
            "dependencies",
            "invalid spec with spaces",
            "npm/repo#v2.0.0",
            true,
        ),
    ] {
        let recorded = if old.is_empty() {
            json!({})
        } else {
            json!({(section):{"repo":old}})
        };
        let lock=Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":recorded,"node_modules/repo":{"version":"1.0.0","resolved":format!("git+ssh://git@github.com/npm/repo.git#{SHA}")}}})).unwrap();
        let tree =
            Arborist::load_from_shrinkwrap(lock, Some(json!({(section):{"repo":new}}))).unwrap();
        let edge = &tree.inventory.get("").unwrap().edges_out["repo"];
        assert_eq!(tree.edge_valid(edge), valid, "{section}: {old} -> {new}");
    }
}

#[test]
fn workspace_named_ref_is_refetched_even_when_version_does_not_change() {
    let tmp = tempfile::tempdir().unwrap();
    let member = tmp.path().join("packages/app");
    std::fs::create_dir_all(&member).unwrap();
    let project = json!({"name":"root","workspaces":["packages/*"]});
    let mut app = json!({"name":"app","version":"1.0.0","dependencies":{"repo":"npm/repo#main"}});
    std::fs::write(member.join("package.json"), app.to_string()).unwrap();
    let arb = Arborist::new(tmp.path());
    let package = json!({"name":"repo","version":"1.2.3","resolved":format!("git+https://github.com/npm/repo.git#{SHA}")});
    let original = arb
        .build_ideal_tree_at(project.clone(), None, &[], |_| Ok(package.clone()))
        .unwrap();
    let lock = Shrinkwrap::from_json(original.lockfile_v3().unwrap()).unwrap();
    let locked = Arborist::load_from_shrinkwrap(lock, Some(project.clone())).unwrap();
    arb.build_ideal_tree_at(project.clone(), Some(&locked), &[], |_| {
        panic!("unchanged ref")
    })
    .unwrap();
    app["dependencies"]["repo"] = json!("npm/repo#next");
    std::fs::write(member.join("package.json"), app.to_string()).unwrap();
    let mut fetched = 0;
    arb.build_ideal_tree_at(project, Some(&locked), &[], |edge| {
        assert_eq!(edge.from, "packages/app");
        assert_eq!(edge.spec, "npm/repo#next");
        fetched += 1;
        Ok(package.clone())
    })
    .unwrap();
    assert_eq!(fetched, 1);
}

#[test]
fn unsupported_dependency_type() {
    let kid = Node::new("node_modules/kid", json!({"name":"kid"})).unwrap();
    let request = json!({"type":"not a type"});
    let mut errors = Vec::new();
    assert!(!kid.dep_valid_request(&request, None, &mut errors));
    assert_eq!(
        errors,
        [json!({
            "message":"Unsupported dependency type",
            "dependency":"kid",
            "requested":request
        })]
    );
}

#[test]
fn serialized_requests_use_the_parsed_source() {
    let kid = Node::new("node_modules/kid", json!({"version":"1.2.3"})).unwrap();
    let mut errors = Vec::new();
    let valid = json!({"type":"range","rawSpec":"^1","fetchSpec":"^2"});
    assert!(kid.dep_valid_request(&valid, None, &mut errors));
    assert!(!kid.dep_valid_request(&json!("2"), None, &mut errors));
    assert!(errors.is_empty());
    let inconsistent = json!({"type":"git","rawSpec":"^1"});
    assert!(!kid.dep_valid_request(&inconsistent, Some("*"), &mut errors));
    assert_eq!(errors[0]["message"], "Inconsistent dependency type");
}

// npm/cli 7acc3775 test/dep-valid.js: "probably the same-ish, hopefully"
// and "too uncertain, nope". An empty resolution is also falsy in tarballValid.
#[test]
fn legacy_tarball_request_only_fills_a_missing_resolution() {
    let mut package = json!({"_requested":{"saveSpec":"file:tarball.tgz"}});
    let valid = |pkg| {
        Node::new("node_modules/kid", pkg)
            .unwrap()
            .dep_valid("./tarball.tgz")
    };
    assert!(valid(package.clone()));
    package["resolved"] = json!("");
    assert!(valid(package.clone()));
    package["resolved"] = json!("file:other.tgz");
    assert!(!valid(package));
    assert!(!valid(json!({})));
}

// npm/cli 7acc3775 test/dep-valid.js "same tarball" / "different tarball".
// Resolve the relative request against its own base, not the process cwd.
#[test]
fn relative_tarball_request_matches_its_absolute_fetch_path() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("tarball.tgz");
    let node = Node::new(
        "node_modules/kid",
        json!({"resolved":format!("file:{}", path.display())}),
    )
    .unwrap();
    let other = tmp.path().join("other");
    for (base, expected) in [(tmp.path(), true), (other.as_path(), false)] {
        let spec = modpkg_npm_package_arg::npa("./tarball.tgz", base).unwrap();
        assert_eq!(node.satisfies_spec(&spec), expected);
    }
}

// npm/cli 7acc3775 test/dep-valid.js "invalid tag name" and "range that
// is acceptable": both attempts report to the requestor, in evaluation order.
#[test]
fn alternate_requests_record_errors_only_when_evaluated() {
    let kid = Node::new("node_modules/kid", json!({"version":"1.2.3"})).unwrap();
    let invalid = "!!@#$%!#@$!";
    let mut errors = Vec::new();
    assert!(kid.dep_valid_request(&json!("1.x"), Some(invalid), &mut errors));
    assert!(errors.is_empty());
    assert!(!kid.dep_valid_request(&json!("2.x"), Some(invalid), &mut errors));
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["requested"], invalid);
    assert_eq!(errors[0]["dependency"], "kid");
    assert!(kid.dep_valid_request(&json!(invalid), Some("1.x"), &mut errors));
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0], errors[1]);
}

// npm/cli 7acc3775 test/dep-valid.js "remote url match", tagged
// registry, and tarball fallback cases after lib/node.js construction.
#[test]
fn legacy_resolution_obeys_explicit_source_and_relocation_rules() {
    let url = "https://registry/abbrev-1.1.1.tgz";
    let other = "https://registry/other.tgz";
    let valid = |pkg, spec: &str| Node::new("node_modules/kid", pkg).unwrap().dep_valid(spec);
    assert!(valid(json!({"_resolved":url}), url));
    assert!(!valid(json!({"_resolved":url}), other));
    assert!(valid(json!({"_resolved":url,"resolved":""}), "latest"));
    assert!(!valid(json!({"_resolved":url,"resolved":other}), url));
    let git = json!({"_resolved":"npm/repo#main"});
    assert!(!valid(git.clone(), "latest"));
    assert!(valid(git, "npm/repo#main"));

    let mut archive = json!({
        "_resolved":"file:other.tgz",
        "_requested":{"saveSpec":"file:tarball.tgz"}
    });
    assert!(!valid(archive.clone(), "./tarball.tgz"));
    archive["_where"] = json!("/old");
    assert!(valid(archive, "./tarball.tgz"));
}

// npm/cli 7acc3775 test/dep-valid.js "invalid tag name" combined with
// lib/dep-valid.js's independent acceptDependencies request.
#[test]
fn invalid_request_does_not_mask_an_accepted_provider() {
    for primary in ["invalid tag!", "2", "1"] {
        for alt in ["1", "3", "bad tag!", ""] {
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{
                    "":{
                        "name":"project","dependencies":{"kid":primary},
                        "acceptDependencies":{"kid":alt}
                    },
                    "node_modules/kid":{"version":"1.2.3"}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let kid = tree.inventory.get("node_modules/kid").unwrap();
            let edge = &tree.inventory.get("").unwrap().edges_out["kid"];
            let matched = primary == "1" || matches!(alt, "" | "1");
            assert_eq!(tree.satisfied_by(edge, kid), matched);
            assert_eq!(tree.edge_valid(edge), matched);
            if primary == "invalid tag!" {
                assert!(kid.check_dependency(Some(primary), Some(alt)).is_err());
            }
        }
    }
}

// npm/cli 7acc3775 test/dep-valid.js "invalid request all together"
// plus "range that is acceptable". Preserve both diagnostics in order.
#[test]
fn absent_spec_records_the_error_before_testing_the_alternate() {
    let kid = Node::new("node_modules/kid", json!({"version":"1.2.3"})).unwrap();
    let bad = "!!@#$%!#@$!";
    for raw in [json!(null), json!(false), json!(0)] {
        for (alt, valid, count) in [("1", true, 1), ("2", false, 1), (bad, false, 2)] {
            let mut errors = Vec::new();
            let accepted = kid.dep_valid_request(&raw, Some(alt), &mut errors);
            assert_eq!(accepted, valid);
            assert_eq!(errors.len(), count);
            assert_eq!(errors[0]["message"], "Invalid dependency specifier");
            assert_eq!(errors[0]["dependency"], "kid");
            assert_eq!(errors[0]["requested"], raw);
            if count == 2 {
                assert_eq!(errors[1]["requested"], bad);
            }
        }
    }
    let mut errors = Vec::new();
    assert!(!kid.dep_valid_request(&json!({"type":"range"}), Some("1"), &mut errors));
}

// npm/cli 7acc3775 test/dep-valid.js "git tag/branch change detected
// via lockfile committish" plus a separately evaluated accepted request.
#[test]
fn accepted_git_ref_is_compared_with_the_original_lock() {
    let url = format!("git+ssh://git@github.com/npm/repo.git#{SHA}");
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"dependencies":{"repo":"npm/repo#main"}},
            "node_modules/repo":{"version":"1.2.3","resolved":url}
        }
    }))
    .unwrap();
    for primary in ["npm/repo#other", "2"] {
        for (alt, valid) in [
            ("npm/repo#main", true),
            ("npm/repo#other", false),
            ("1", true),
            ("2", false),
        ] {
            let project = json!({
                "dependencies":{"repo":primary},
                "acceptDependencies":{"repo":alt}
            });
            let tree = Arborist::load_from_shrinkwrap(lock.clone(), Some(project)).unwrap();
            let edge = &tree.root().unwrap().edges_out["repo"];
            let node = tree.inventory.get("node_modules/repo").unwrap();
            assert_eq!(tree.satisfied_by(edge, node), valid, "{primary} {alt}");
            assert_eq!(tree.edge_valid(edge), valid, "{primary} {alt}");
        }
    }
}

// npm/cli 7acc3775 lib/node.js satisfies and test/dep-valid.js
// "links must point at intended target", with a positional alias.
#[test]
fn directory_selectors_resolve_relative_to_the_root_for_links_only() {
    let package = json!({"name":"lib","version":"1.0.0"});
    let mut link = Node::new("node_modules/alias", package.clone()).unwrap();
    link.target = Some("lib".into());
    let copy = Node::new("node_modules/alias", package).unwrap();
    for request in [
        "./lib",
        "./lib/",
        "file:lib",
        "file:./lib/",
        "alias@./lib",
        "alias@file:lib",
    ] {
        assert!(link.satisfies(request), "{request}");
        assert!(!copy.satisfies(request), "{request}");
    }
    for request in ["lib@./lib", "./else", "file:./else"] {
        assert!(!link.satisfies(request), "{request}");
    }
}

// npm/cli 7acc3775 lib/node.js satisfies and lib/dep-valid.js linkValid.
// The synthetic root resolves positional directory requests lexically,
// independently of whether these paths are permitted for installation.
#[test]
fn positional_directory_selectors_use_the_parsed_fetch_path() {
    let mut link = Node::new("node_modules/dep", json!({"name":"dep"})).unwrap();
    link.target = Some("foo/bar".into());
    let base = std::path::Path::new("project");
    for (request, valid) in [
        ("dep@foo/bar/", true),
        ("dep@foo/bar", false),
        ("dep@./foo/bar", true),
        ("dep@./xx/../foo/bar", true),
        ("dep@file:foo/bar", true),
        ("dep@foo/./bar", true),
        ("foo/./bar", true),
        ("./foo/bar", true),
        ("dep@foo/bar/baz", false),
        ("dep@file:./foo/bar", true),
        ("dep@file:FOO/bar", cfg!(windows)),
        ("dep@file:./foo/../bar", false),
    ] {
        let parsed = modpkg_npm_package_arg::npa(request, base).unwrap();
        assert_eq!(link.satisfies(request), valid, "{request}");
        assert_eq!(link.satisfies_spec(&parsed), valid, "{request}");
    }
}

// npm/cli 7acc3775 test/dep-valid.js "unsupported dependency type"
// and "invalid request all together". npm 11.21.3 distinguishes a
// missing type on a truthy request from a missing request.
#[test]
fn truthy_requests_without_a_string_type_report_unsupported() {
    let kid = Node::new("node_modules/kid", json!({"version":"1.2.3"})).unwrap();
    for raw in [
        json!({}),
        json!([]),
        json!(1),
        json!(true),
        json!({"type":null}),
        json!({"type":0}),
    ] {
        let mut errors = Vec::new();
        assert!(!kid.dep_valid_request(&raw, None, &mut errors));
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0]["message"], "Unsupported dependency type");
        assert_eq!(errors[0]["dependency"], "kid");
        assert_eq!(errors[0]["requested"], raw);
    }
}

// npm/cli 7acc3775 test/dep-valid.js "basic" (links must point at
// intended target). linkValid uses relative(realpath, fetchSpec), so
// equivalent spellings work for both raw and pre-parsed requests.
#[test]
fn diagnostic_directory_requests_compare_the_reparsed_target() {
    let mut link = Node::new("node_modules/kid", json!({"name":"kid"})).unwrap();
    link.target = Some("lib/kid".into());
    let copy = Node::new("node_modules/kid", json!({"name":"kid"})).unwrap();
    let mut errors = Vec::new();
    for request in ["./lib/kid", "file:./lib/kid/", "./lib/old/../kid"] {
        let parsed = json!({"type":"directory","rawSpec":request,"fetchSpec":"wrong"});
        for raw in [json!(request), parsed] {
            assert!(link.dep_valid_request(&raw, None, &mut errors));
            assert!(!copy.dep_valid_request(&raw, None, &mut errors));
        }
        assert!(link.dep_valid_request(&json!("2"), Some(request), &mut errors));
    }
    let other = json!({"type":"directory","rawSpec":"./other","fetchSpec":"lib/kid"});
    assert!(!link.dep_valid_request(&other, None, &mut errors));
    assert!(errors.is_empty());
}
