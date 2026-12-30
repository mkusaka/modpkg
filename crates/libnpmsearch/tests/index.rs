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
    let mut options = Options::parse("from=1&quality=1&popularity=2&maintenance=3").unwrap();
    options.limit = 3;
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

#[test]
fn sort_weights() {
    for (key, expected) in [
        ("quality", (1., 0., 0.)),
        ("popularity", (0., 1., 0.)),
        ("maintenance", (0., 0., 1.)),
        ("optimal", (0.65, 0.98, 0.5)),
    ] {
        let opts = Options::parse(&format!("sortBy={key}&quality=9")).unwrap();
        assert_eq!((opts.quality, opts.popularity, opts.maintenance), expected);
    }
}
