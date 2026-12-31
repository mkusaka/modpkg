//! Local query cases adapted from workspaces/arborist/test/query-selector-all.js.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::json;
fn graph() -> Tree {
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"project","version":"1.0.0","private":true,"dependencies":{"foo":"2","bar":"2","missing":"^1"},"devDependencies":{"tool":"*"}},
        "node_modules/foo":{"version":"2.2.2","dependencies":{"bar":"1","cycle":"*"},"keywords":["color","TEST"]},
        "node_modules/foo/node_modules/bar":{"version":"1.4.0","funding":[{"type":"GitHub"}]},
        "node_modules/bar":{"version":"2.0.0","engines":{"node":">=16"},"license":"MIT"},
        "node_modules/tool":{"version":"1.0.0","dependencies":{"bar":"2","broken":"^3"}},
        "node_modules/broken":{"version":"1.0.0"},
        "node_modules/cycle":{"version":"1.0.0","dependencies":{"foo":"2"}},
        "node_modules/@scope/extra":{"version":"2.0.0-beta.45"}
    }})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn local_selectors() {
    let tree = graph();
    for (q, r) in [
        ("", ""),
        (":root,:scope", "project"),
        (":root > *", "bar,foo,tool"),
        (":private", "project"),
        (":root > #foo:has(> #bar:semver(1.4.0))", "foo"),
        ("#foo #bar", "bar"),
        (r"#\66 oo #bar", "bar"),
        (r"#\000066oo > #bar", "bar"),
        (r"#@scope/\65xtra", "@scope/extra"),
        (r":attr(de\70 endencies,[foo])", "project,cycle"),
        ("#foo ~ #tool", "tool"),
        (":root > #foo > :empty", "bar"),
        (":is(#bar, #foo):not(:empty)", "foo"),
        (":root > :not(#foo, #tool)", "bar"),
        (":deduped", "bar,foo"),
        (":invalid", "broken"),
        (":missing", "missing"),
        (":extraneous", "@scope/extra"),
        (":type(range):empty", "bar,broken,bar"),
        (".prod.dev", "bar"),
        (":path(node_modules/*):semver(>=2)", "bar,foo"),
        (":path(**/bar)", "bar,bar"),
        (":semver(^2.0.0, [version], gtr)", ""),
        (":semver(2.0.0, [version], gt)", "foo"),
        (":semver(18.0.0, :attr(engines, [node]))", "bar"),
        ("[keywords=test i]", "foo"),
        (r#"[keywords="test"I]"#, "foo"),
        (r#"[keywords="test" s]"#, ""),
        ("[keywords=test\tI]", "foo"),
        (r#"[license="M\49 T" S]"#, "bar"),
        (r#"[license=\00004dIT]"#, "bar"),
        (r#"[lic\ense=MIT]"#, ""),
        (r#":attr(funding, :attr([type="Git\48 ub" s]))"#, "bar"),
        ("[name^=b][license$=IT]", "bar"),
        (":attr(funding, :attr([type=github i]))", "bar"),
        ("#@scope/extra:semver(2.0.0-beta.45)", "@scope/extra"),
        ("#foo > *:not(:empty)", "cycle"),
    ] {
        let items = tree.query_selector_all(q, "").unwrap();
        let names = items
            .iter()
            .map(|item| item.node.name.as_str())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(names, r, "{q}");
    }
    assert_eq!(
        tree.query_selector_all(":scope > *", "node_modules/foo")
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn query_errors() {
    for (q, code) in [
        (":foo", "EQUERYNOPSEUDO"),
        (".foo", "EQUERYNODEPTYPE"),
        (":attr(foo, bar)", "EQUERYATTR"),
        ("node", "EQUERYNOSELECTOR"),
        (":semver(1.0.0, [version], eqqq)", "EQUERYINVALIDOPERATOR"),
        (":semver(nope)", "EQUERYINVALIDSEMVER"),
        (":has([foo]) )", "EQUERYNOSELECTOR"),
    ] {
        let tree = graph();
        assert_eq!(
            tree.query_selector_all(q, "").err().unwrap().code,
            code,
            "{q}"
        );
    }
}

fn matrix_tree() -> Tree {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/query-matrix.json")).unwrap();
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion": 3,
        "packages": fixture["packages"],
    }))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn scope_selects_the_requested_node_and_its_direct_dependencies() {
    let tree = matrix_tree();
    let foo = tree.query_selector_all("#foo", "").unwrap();
    assert_eq!(foo.len(), 1);
    let location = &foo[0].node.location;
    for (selector, expected) in [
        (":scope", "foo@2.2.2"),
        (":scope > *", "dash-separated-pkg@1.0.0,bar@1.4.0"),
    ] {
        let items = tree.query_selector_all(selector, location).unwrap();
        let ids = items
            .iter()
            .map(|item| {
                let version = item.node.package["version"].as_str().unwrap();
                format!("{}@{version}", item.node.name)
            })
            .collect::<Vec<_>>();
        assert_eq!(ids.join(","), expected, "{selector}");
    }
}

#[test]
fn link_traversal_keeps_edge_types_and_workspace_paths_distinct() {
    let tree = matrix_tree();
    for (selector, expected) in [
        (".workspace.dev", "node_modules/a"),
        (".prod.dev", "node_modules/a,node_modules/moo"),
        (".dev #baz", "node_modules/baz"),
        (".dev#baz", ""),
        (".workspace:path(a)", "a,node_modules/a"),
        (".workspace:path(node_modules/*)", ""),
        (":path(node_modules/foo/../ipsum)#sit", "node_modules/ipsum"),
        (":type(alias)#ipsum", "node_modules/ipsum"),
        (":invalid", "node_modules/lorem"),
        (":invalid:type(tag)", "node_modules/lorem"),
        (":overridden:invalid", ""),
    ] {
        let items = tree.query_selector_all(selector, "").unwrap();
        let paths = items
            .iter()
            .map(|item| item.node.location.as_str())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(paths, expected, "{selector}");
    }
}

#[test]
fn nested_is_returns_descendants_and_empty_semver_keeps_prereleases() {
    let tree = graph();
    for (selector, expected) in [
        (":root > *:is(#foo > #bar)", "bar"),
        (":root > *:is(#foo > #bar):semver(1)", "bar"),
        ("#@scope/extra:semver()", "@scope/extra"),
        ("#@scope/extra:semver(*)", ""),
        (":path(.)", "project"),
    ] {
        let items = tree.query_selector_all(selector, "").unwrap();
        let names = items
            .iter()
            .map(|item| item.node.name.as_str())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(names, expected, "{selector}");
    }
}

#[test]
fn detached_missing_nodes_retain_constructor_flags_and_pending_combinators() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"app","dependencies":{"top":"1","a":"1","b":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"under-a":"*"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"under-b":"*"}}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (selector, expected) in [
        (":missing.dev", "top,under-a,under-b"),
        (":missing.optional", "top,under-a,under-b"),
        (":missing.peer", "top,under-a,under-b"),
        (":missing:extraneous", "top,under-a,under-b"),
        (":missing:link", ""),
        (":missing.prod", ""),
        (":missing:invalid", ""),
        ("#a:missing", "top,under-a,under-b"),
        ("#a > :missing", "under-a"),
        ("#a > #absent:missing", "top,under-a,under-b"),
        (":root > :missing", "top"),
        (":missing:not(#top)", "under-a,under-b"),
        ("*:has(> :missing)", "app,a,b"),
        ("*:not(:missing)", "app,a,b"),
        (":missing:not(:missing)", "top,under-a,under-b"),
        (":has(:is(:missing))", "app,a,b"),
        (":is(:missing):root", ""),
        (":is(:missing):not(*)", ""),
        (":is(:missing):has(:root)", ""),
        (":is(:missing):invalid", ""),
        (":not(:root)", "app,a,b"),
        (":not(:scope)", "app,a,b"),
        (":scope:not(:root)", "app"),
        (":root:is(:root)", ""),
        (":has(:is(:scope))", ""),
        (":has(:scope)", "app,a,b"),
        (":has(:root)", "app"),
        (":missing:has(:root)", "top,under-a,under-b"),
        (":not(#a):is(:root,#b)", "b"),
    ] {
        let found = tree.query_selector_all(selector, "").unwrap();
        let names = found
            .iter()
            .map(|item| item.node.name.as_str())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(names, expected, "{selector}");
    }
}

#[test]
fn private_package_selection_and_provider_inputs_use_the_same_truthiness() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"app","version":"1.0.0","dependencies":{"internal":"1","public":"1"}},
        "node_modules/internal":{"version":"1.0.0","private":"false"},
        "node_modules/public":{"version":"1.0.0","private":0}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let mut names = Vec::new();
    let selected = tree
        .query_with_outdated(":outdated", "", |node, _| {
            names.push(node.name.clone());
            Ok(false)
        })
        .unwrap();
    assert!(selected.is_empty());
    assert_eq!(names, ["public"]);
    let mut body = None;
    let selected = tree
        .query_with_providers(
            ":vuln",
            "",
            |_, _| unreachable!(),
            |payload| {
                body = Some(payload.clone());
                Ok(json!({}))
            },
        )
        .unwrap();
    assert!(selected.is_empty());
    assert_eq!(body, Some(json!({"public":["1.0.0"]})));
}

#[test]
fn empty_nested_selectors_retain_the_candidates_and_bare_pseudos_have_no_children() {
    let tree = graph();
    let paths = |query| {
        tree.query_selector_all(query, "")
            .unwrap()
            .into_iter()
            .map(|item| item.node.location.clone())
            .collect::<Vec<_>>()
    };
    for (query, equivalent) in [
        (":is()", "*"),
        (":has( )", "*"),
        (":not", "*"),
        (":not()", "#absent"),
        (":has", "#absent"),
        (":is", "#absent"),
        (":scope > :is()", ":scope > *"),
        (":scope > :not()", "#absent"),
        (":root ~", ":root"),
        (">", "*"),
        ("~", "*"),
        ("#absent+#foo", "#foo"),
        ("#foo,", "#foo"),
        (",#foo", "*"),
        (":type(>)", "#absent"),
    ] {
        assert_eq!(paths(query), paths(equivalent), "{query}");
    }
}

#[test]
fn query_attribute_validation_precedes_empty_candidates_and_semver_evaluation() {
    let tree = graph();
    for (query, code) in [
        ("#absent:attr(foo,bar)", "EQUERYATTR"),
        (":semver(#foo,invalid)", "EQUERYATTR"),
        (":semver([version],)", "EQUERYTARGET"),
        (":semver(1,[version],+)", "ESEMVERFUNC"),
        (":attr(,foo)", "EQUERYTARGET"),
    ] {
        let error = tree.query_selector_all(query, "").err().unwrap();
        assert_eq!(error.code, code, "{query}");
    }
}

// The Arborist library can be queried directly without CLI projection.
// node.js isTop includes globalTop, independent of the physical link type.
#[test]
fn loaded_global_inventory_keeps_scoped_top_level_packages_in_link_queries() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let direct = root.join("node_modules/@scope/demo");
    let child = direct.join("node_modules/child");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(
        direct.join("package.json"),
        r#"{"name":"@scope/demo","version":"1.0.0","dependencies":{"child":"1"}}"#,
    )
    .unwrap();
    std::fs::write(
        child.join("package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
    let arb = Arborist::new(&root);
    let global = arb.load_global_actual(|_| true).unwrap();
    for (selector, location) in [
        (":link", "node_modules/@scope/demo"),
        (":link > *", "node_modules/@scope/demo/node_modules/child"),
    ] {
        let nodes = global.query_selector_all(selector, "").unwrap();
        assert_eq!(nodes.len(), 1, "{selector}");
        assert_eq!(nodes[0].node.location, location);
    }
    let local = arb.load_actual().unwrap();
    assert!(local.query_selector_all(":link", "").unwrap().is_empty());
}

// npm/cli 7acc3775 test/query-selector-all.js :invalid, :deduped and
// :missing, after removing an owner as in lib/node.js root reassignment.
#[test]
fn queries_ignore_detached_owners_and_report_only_required_missing_edges() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"plugin":"1","owner":"1"},"optionalDependencies":{"extra":"1"}},
        "node_modules/plugin":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/owner":{"version":"1.0.0","optionalDependencies":{"shared":"next"}},
        "node_modules/shared":{"version":"1.0.0"},
        "node_modules/extra":{"version":"1.0.0"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let selectors = [
        "#shared:deduped",
        ".optional#shared",
        "#shared:type(tag)",
        "#shared:invalid",
    ];
    for selector in selectors {
        assert_eq!(tree.query_selector_all(selector, "").unwrap().len(), 1);
    }
    tree.inventory.delete("node_modules/owner").unwrap();
    tree.inventory.delete("node_modules/extra").unwrap();
    for selector in selectors {
        assert!(tree.query_selector_all(selector, "").unwrap().is_empty());
    }
    let missing = tree.query_selector_all(":missing", "").unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].node.name, "owner");
}

// npm/cli 7acc3775 lib/query-selector-all.js outdatedPseudo and vulnPseudo
// use Node.isProjectRoot before handing package identities to providers.
#[test]
fn provider_inputs_exclude_both_project_roots_but_keep_an_independent_alias() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"app","version":"1.0.0"},
        "physical":{"name":"app","version":"1.0.0"},
        "node_modules/alias":{"link":true,"resolved":"physical"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let mut root = tree.root().unwrap().clone();
    root.target = Some("physical".into());
    tree.inventory.add(root);
    tree.reload_edges().unwrap();

    let mut names = Vec::new();
    tree.query_with_outdated(":outdated", "", |node, _| {
        names.push(node.name.clone());
        Ok(false)
    })
    .unwrap();
    assert_eq!(names, ["alias"]);
    let detached = graph();
    for (tree, selector, expected) in [
        (&tree, ":vuln", json!({"alias":["1.0.0"]})),
        (&detached, ":missing:vuln", json!({})),
    ] {
        let mut body = None;
        tree.query_with_providers(
            selector,
            "",
            |_, _| unreachable!(),
            |payload| {
                body = Some(payload.clone());
                Ok(json!({}))
            },
        )
        .unwrap();
        assert_eq!(body, Some(expected));
    }
}
