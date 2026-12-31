//! Translation of URL and sort parameter tests from workspaces/libnpmsearch/test/index.js.
use modpkg_libnpmsearch::{Options, search_url};

#[test]
fn search_params_and_registry() {
    for registry in ["https://registry.npmjs.org/", "https://mock.reg/"] {
        let url = search_url(registry, &["oo".into()], &Options::default()).unwrap();
        assert_eq!(
            url.as_str(),
            format!(
                "{registry}-/v1/search?text=oo&size=20&from=0&quality=0.65&popularity=0.98&maintenance=0.5"
            )
        );
    }
    let query = "from=1&quality=1&popularity=2&maintenance=3";
    let options = Options::parse_with_limit(query, Some(3)).unwrap();
    let url = search_url("https://mock.reg/", &["a".into(), "&b".into()], &options).unwrap();
    assert_eq!(
        url.query(),
        Some("text=a+%26b&size=3&from=1&quality=1&popularity=2&maintenance=3")
    );
}

// npm/cli 7acc3775 workspaces/libnpmsearch/test/index.js "basic test
// supports nested options" with workspaces/config searchopts.flatten.
#[test]
fn nested_search_options_count_empty_pairs_and_preserve_js_value_types() {
    let raw = format!("{}from=17&sortBy=quality", "&".repeat(999));
    let options = Options::parse(&raw).unwrap();
    assert_eq!(options.from, 17);
    assert_eq!(options.quality, 0.65);
    let options = Options::parse(&format!("&{raw}")).unwrap();
    assert_eq!(options.from, 0);
    for query in ["detailed=false", "detailed=0", "detailed=&detailed="] {
        assert!(Options::parse(query).unwrap().detailed, "{query}");
    }
    assert!(!Options::parse("detailed=").unwrap().detailed);
    let options = Options::parse("quality=2&sortBy=optimal&sortBy=quality").unwrap();
    assert_eq!(options.quality, 2.0);
}

// npm/cli 7acc3775 workspaces/libnpmsearch/test/index.js
// "basic test supports nested options" and lib/commands/search.js.
#[test]
fn top_level_size_replaces_only_the_nested_limit() {
    let query = "limit=bad&from=1&sortBy=quality";
    assert!(Options::parse(query).is_err());
    for limit in [0, 20, 42] {
        let opts = Options::parse_with_limit(query, Some(limit)).unwrap();
        assert_eq!(opts.limit, limit);
        assert_eq!(opts.from, 1);
        assert_eq!(opts.quality, 1.0);
    }
    assert!(Options::parse_with_limit("from=bad", Some(20)).is_err());
}

// npm/cli 7acc3775 workspaces/libnpmsearch/test/index.js "sortBy" cases
// combined with "basic test supports nested options".
#[test]
fn sort_weights() {
    for (key, expected) in [
        ("quality", (1., 0., 0.)),
        ("popularity", (0., 1., 0.)),
        ("maintenance", (0., 0., 1.)),
        ("optimal", (0.65, 0.98, 0.5)),
    ] {
        for query in [
            format!("sortBy={key}&quality=9"),
            format!("quality=&sortBy={key}&maintenance=unknown"),
            format!("popularity=1e999&sortBy={key}"),
            format!("sortBy={key}&quality=x&quality=y"),
        ] {
            let opts = Options::parse(&query).unwrap();
            let weights = (opts.quality, opts.popularity, opts.maintenance);
            assert_eq!(weights, expected, "{query}");
        }
    }
    for query in [
        "quality=",
        "sortBy=unknown&maintenance=unknown",
        "sortBy=quality&sortBy=optimal&quality=x",
        "sortBy=quality&from=bad",
    ] {
        assert!(Options::parse(query).is_err(), "{query}");
    }
}
