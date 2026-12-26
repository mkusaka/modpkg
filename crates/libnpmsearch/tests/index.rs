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
