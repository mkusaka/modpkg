//! npm/node-semver test/bin/semver.js and its TAP snapshots.
#[path = "../examples/semver/args.rs"]
mod args;
use args::run;
#[test]
fn inc_tests() {
    assert_eq!(run(&["-i", "1.2.3"]), (0, "1.2.4\n".into(), "".into()));
    assert_eq!(run(&["-i", "invalid", "1.0.0"]),(0,"1.0.1\n".into(),"Invalid value for -i; defaulting to 'patch'. This may become a failure in future major versions.\n".into()));
    assert_eq!(
        run(&["-i", "major", "-i", "minor", "1.0.0"]),
        (0, "1.1.0\n".into(), "".into())
    );
    assert_eq!(
        run(&["-i", "major", "1.0.0"]),
        (0, "2.0.0\n".into(), "".into())
    );
    assert_eq!(
        run(&["-i", "major", "1.0.0", "1.0.1"]),
        (
            1,
            "".into(),
            "--inc can only be used on a single version with no range\n".into()
        )
    );
    assert_eq!(
        run(&["-i", "premajor", "1.0.0", "--preid=beta", "-n", "1"]),
        (0, "2.0.0-beta.1\n".into(), "".into())
    );
    assert_eq!(
        run(&["-i", "premajor", "1.0.0", "--preid=beta", "-n", "false"]),
        (0, "2.0.0-beta\n".into(), "".into())
    );
    assert_eq!(
        run(&["-i", "premajor", "1.0.0", "--preid=beta"]),
        (0, "2.0.0-beta.0\n".into(), "".into())
    );
    assert_eq!(
        run(&["-i", "release", "1.0.0-pre"]),
        (0, "1.0.0\n".into(), "".into())
    );
}
#[test]
fn coercing() {
    assert_eq!(
        run(&["1.2.3.4.5.6", "-c", "--rtl", "--ltr"]),
        (0, "1.2.3\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3.4.5.6", "-c", "--rtl"]),
        (0, "4.5.6\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3.4.5.6", "-c"]),
        (0, "1.2.3\n".into(), "".into())
    );
    assert_eq!(run(&["not a version", "-c"]), (1, "".into(), "".into()));
    assert_eq!(
        run(&["not a version", "1.2.3", "-c"]),
        (0, "1.2.3\n".into(), "".into())
    );
}
#[test]
fn sorting_and_filtering() {
    assert_eq!(
        run(&["1.2.3", "-v", "3.2.1", "--version", "2.3.4", "-rv"]),
        (0, "3.2.1\n2.3.4\n1.2.3\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3", "-v", "3.2.1", "--version", "2.3.4"]),
        (0, "1.2.3\n2.3.4\n3.2.1\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3", "3.2.1", "-r", "2.x"]),
        (1, "".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3", "3.2.1", "-r", "2.x", "2.3.4"]),
        (0, "2.3.4\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3", "3.2.1", "2.3.4"]),
        (0, "1.2.3\n2.3.4\n3.2.1\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3", "3.2.1", "2.3.4", "2.3.4-beta"]),
        (0, "1.2.3\n2.3.4-beta\n2.3.4\n3.2.1\n".into(), "".into())
    );
    assert_eq!(
        run(&[
            "1.2.3",
            "3.2.1",
            "2.3.4",
            "2.3.4-beta",
            "2.0.0asdf",
            "-r",
            "2.x",
            "-p"
        ]),
        (0, "2.3.4-beta\n2.3.4\n".into(), "".into())
    );
    assert_eq!(
        run(&[
            "1.2.3",
            "3.2.1",
            "2.3.4",
            "2.3.4-beta",
            "2.0.0asdf",
            "-r",
            "2.x"
        ]),
        (0, "2.3.4\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3beta", "-l"]),
        (0, "1.2.3-beta\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3foo", "1.2.3-bar", "-l"]),
        (0, "1.2.3-bar\n1.2.3-foo\n".into(), "".into())
    );
    assert_eq!(
        run(&["1.2.3foo", "1.2.3-bar"]),
        (0, "1.2.3-bar\n".into(), "".into())
    );
    assert_eq!(
        run(&[
            "3.2.1",
            "2.3.4",
            "2.3.4-beta",
            "2.0.0asdf",
            "-r",
            "2.x",
            "-p",
            "-l"
        ]),
        (0, "2.0.0-asdf\n2.3.4-beta\n2.3.4\n".into(), "".into())
    );
}
#[test]
fn help_output() {
    for args in [&["-h"][..], &["-?"], &["--help"], &[]] {
        let (code, out, err) = run(args);
        assert_eq!(code, 0);
        assert!(err.is_empty());
        assert_eq!(out, include_str!("fixtures/help.txt"));
    }
}
#[test]
fn args_with_equals() {
    for (argv, expected) in [
        (vec!["--version=1.2.3"], "1.2.3"),
        (vec!["--range=1", "1.2.3", "2.3.4"], "1.2.3"),
        (vec!["--increment=major", "1.0.0"], "2.0.0"),
        (
            vec!["--increment=premajor", "--preid=beta", "1.0.0"],
            "2.0.0-beta.0",
        ),
    ] {
        let split: Vec<_> = argv.iter().flat_map(|a| a.split('=')).collect();
        let actual = run(&argv);
        assert_eq!(actual, (0, format!("{expected}\n"), String::new()));
        assert_eq!(actual, run(&split));
    }
}
