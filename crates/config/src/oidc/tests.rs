//! npm/cli test/lib/utils/oidc.js, with injected offline responses.
use super::*;
use std::{collections::BTreeMap, fs};

const REG: &str = "https://registry.example/";
const KEY: &str = "//registry.example/:_authToken";
const OTHER: &str = "//other.example/:_authToken";

fn set(cfg: &SharedConfig, source: Source, key: &str, value: &str) {
    cfg.borrow_mut()
        .layers
        .entry(source)
        .or_default()
        .insert(key.into(), vec![value.into()]);
}

fn config() -> SharedConfig {
    let cfg = SharedConfig::default();
    set(&cfg, Source::User, KEY, "fallback");
    cfg
}

fn flat(cfg: &SharedConfig) -> Options {
    Rc::new(RefCell::new(cfg.borrow().flat_at(0)))
}

fn check(opts: &Options, key: &str, expected: Option<&str>) {
    assert_eq!(opts.borrow().get(key), expected.map(Value::from).as_ref());
}

fn gitlab() -> Identity<'static> {
    Identity {
        provider: Provider::Gitlab,
        token: Some("identity"),
    }
}

fn run(state: &mut Exchange, cfg: &SharedConfig, opts: &Options, token: Option<&str>) {
    let result = state.run(
        cfg,
        opts,
        REG,
        gitlab(),
        |_| unreachable!(),
        |id| {
            assert_eq!(id, "identity");
            Ok(token.map(str::to_owned))
        },
    );
    assert_eq!(result, token.is_some());
}

#[test]
fn restore_before_failure() {
    for mode in 0..6 {
        let cfg = config();
        let mut state = Exchange::default();
        let first = flat(&cfg);
        run(&mut state, &cfg, &first, Some("temporary"));
        check(&first, KEY, Some("temporary"));
        assert_eq!(cfg.borrow().get(KEY), Some("temporary"));
        assert_eq!(cfg.borrow().get_all_at(Source::User, KEY), ["fallback"]);
        let next = flat(&cfg);
        let provider = match mode {
            3 => Provider::Unsupported,
            4 | 5 => Provider::Github {
                request_permitted: mode == 5,
            },
            _ => Provider::Gitlab,
        };
        let id = Identity {
            provider,
            token: matches!(mode, 0 | 1 | 3).then_some("identity"),
        };
        let mut requested = false;
        let mut exchanged = false;
        let ok = state.run(
            &cfg,
            &next,
            REG,
            id,
            |audience| {
                requested = true;
                assert_eq!(audience, "npm:registry.example");
                None
            },
            |_| {
                exchanged = true;
                if mode == 0 {
                    Err(std::io::Error::other("exchange failed"))
                } else {
                    Ok(None)
                }
            },
        );
        assert!(!ok);
        assert_eq!(requested, mode == 5);
        assert_eq!(exchanged, mode < 2);
        check(&first, KEY, Some("fallback"));
        check(&next, KEY, Some("fallback"));
        check(&flat(&cfg), KEY, Some("fallback"));
        assert!(cfg.borrow().get_all_at(Source::Cli, KEY).is_empty());
        assert_eq!(cfg.borrow().get_all_at(Source::User, KEY), ["fallback"]);
    }
}

#[test]
fn reuse_options_by_source() {
    for source in [
        Some(Source::User),
        Some(Source::Global),
        Some(Source::Project),
        Some(Source::Environment),
        Some(Source::Cli),
        None,
    ] {
        let cfg = SharedConfig::default();
        if let Some(layer) = source {
            set(&cfg, layer, KEY, "fallback");
        }
        let mut state = Exchange::default();
        let opts = flat(&cfg);
        run(&mut state, &cfg, &opts, Some("temporary"));
        let cached = flat(&cfg);
        check(&cached, KEY, Some("temporary"));
        run(&mut state, &cfg, &opts, None);
        let expected = source.map(|_| "fallback");
        check(&opts, KEY, expected);
        check(&flat(&cfg), KEY, expected);
        assert_eq!(cfg.borrow().get(KEY), expected);
        assert_eq!(
            cfg.borrow().get_all_at(Source::User, KEY).is_empty(),
            source != Some(Source::User)
        );
    }
}

#[test]
fn repeated_success() {
    let cfg = config();
    let mut state = Exchange::default();
    for token in [Some("first"), Some("second"), None] {
        let opts = flat(&cfg);
        run(&mut state, &cfg, &opts, token);
        let expected = token.or(Some("fallback"));
        check(&opts, KEY, expected);
        assert_eq!(cfg.borrow().get(KEY), expected);
    }
}

#[test]
fn clear_before_exchange() {
    let cfg = config();
    let mut state = Exchange::default();
    let first = flat(&cfg);
    run(&mut state, &cfg, &first, Some("temporary"));
    let next = flat(&cfg);
    assert!(state.run(
        &cfg,
        &next,
        REG,
        gitlab(),
        |_| unreachable!(),
        |id| {
            check(&first, KEY, Some("fallback"));
            assert_eq!(cfg.borrow().get(KEY), Some("fallback"));
            assert_eq!(id, "identity");
            Ok(Some("new".into()))
        },
    ));
    check(&next, KEY, Some("new"));
    assert_eq!(cfg.borrow().get(KEY), Some("new"));
}

#[test]
fn switch_registry() {
    let cfg = config();
    set(&cfg, Source::User, OTHER, "other");
    let mut state = Exchange::default();
    run(&mut state, &cfg, &flat(&cfg), Some("temporary"));
    let opts = flat(&cfg);
    assert!(state.run(
        &cfg,
        &opts,
        "https://other.example/",
        gitlab(),
        |_| unreachable!(),
        |_| Ok(Some("second".into())),
    ));
    check(&opts, KEY, Some("fallback"));
    check(&opts, OTHER, Some("second"));
    let next = flat(&cfg);
    run(&mut state, &cfg, &next, None);
    check(&next, KEY, Some("fallback"));
    check(&next, OTHER, Some("other"));
    assert_eq!(cfg.borrow().get(OTHER), Some("other"));
}

#[test]
fn preserve_explicit_updates() {
    let cfg = SharedConfig::default();
    let mut state = Exchange::default();
    let opts = flat(&cfg);
    run(&mut state, &cfg, &opts, Some("temporary"));
    set(&cfg, Source::User, KEY, "user-update");
    opts.borrow_mut()
        .insert(KEY.into(), "request-update".into());
    run(&mut state, &cfg, &opts, None);
    assert_eq!(cfg.borrow().get(KEY), Some("user-update"));
    check(&opts, KEY, Some("request-update"));
}

#[test]
fn preserve_runtime_update() {
    let cfg = SharedConfig::default();
    let mut state = Exchange::default();
    run(&mut state, &cfg, &flat(&cfg), Some("temporary"));
    set(&cfg, Source::Cli, KEY, "runtime-update");
    let opts = flat(&cfg);
    run(&mut state, &cfg, &opts, None);
    assert_eq!(
        cfg.borrow().get_all_at(Source::Cli, KEY),
        ["runtime-update"]
    );
    check(&opts, KEY, Some("runtime-update"));
}

#[test]
fn never_save_runtime_token() {
    let root = tempfile::tempdir().unwrap();
    let cfg = SharedConfig::default();
    let layers = [Source::User, Source::Project, Source::Global];
    for source in layers {
        let path = root.path().join(format!("{source:?}"));
        let value = format!("{source:?}-fallback");
        set(&cfg, source, KEY, &value);
        fs::write(&path, format!("{KEY}={value}\n")).unwrap();
        cfg.borrow_mut().paths.insert(source, path);
    }
    let mut state = Exchange::default();
    run(&mut state, &cfg, &flat(&cfg), Some("temporary"));
    assert_eq!(cfg.borrow().get(KEY), Some("temporary"));
    let changes = BTreeMap::from([("color".into(), "false".into())]);
    assert!(cfg.borrow().save(Source::Cli, &changes).is_err());
    for source in layers {
        let config = cfg.borrow();
        config.save(source, &changes).unwrap();
        let saved = fs::read_to_string(&config.paths[&source]).unwrap();
        assert!(saved.contains(&format!("{KEY}={source:?}-fallback")));
        assert!(!saved.contains("temporary"));
    }
}

#[test]
fn switch_config() {
    let cfg = config();
    let mut state = Exchange::default();
    let opts = flat(&cfg);
    run(&mut state, &cfg, &opts, Some("temporary"));
    assert!(!state.run(
        &SharedConfig::default(),
        &Options::default(),
        REG,
        Identity {
            provider: Provider::Unsupported,
            token: None,
        },
        |_| unreachable!(),
        |_| unreachable!(),
    ));
    assert!(cfg.borrow().get_all_at(Source::Cli, KEY).is_empty());
    assert_eq!(cfg.borrow().get(KEY), Some("fallback"));
    check(&opts, KEY, Some("fallback"));
}

#[test]
fn isolate_packages() {
    let cfg = config();
    let mut state = Exchange::default();
    let opts = flat(&cfg);
    opts.borrow_mut().insert(KEY.into(), "specific".into());
    run(&mut state, &cfg, &opts, Some("temporary"));
    let next = flat(&cfg);
    run(&mut state, &cfg, &next, None);
    check(&opts, KEY, Some("specific"));
    check(&next, KEY, Some("fallback"));
}
