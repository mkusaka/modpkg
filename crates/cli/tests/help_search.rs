//! Ported from npm/cli test/lib/commands/help-search.js with installed and built-in topics.
use std::process::{Command, Output};

fn invoke(args: &[&str]) -> Output {
    let root = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env("HOME", root.path())
        .env("USERPROFILE", root.path())
        .env("npm_config_cache", root.path().join("cache"))
        .arg("help-search")
        .args(args)
        .output()
        .unwrap()
}

fn search(args: &[&str]) -> String {
    let result = invoke(args);
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn exec_hits() {
    let output = search(&["exec"]);
    assert!(output.starts_with("Top hits for \"exec\""));
    assert!(
        output
            .lines()
            .any(|line| line.starts_with("mod help exec "))
    );
    assert!(!output.contains('\x1b'));
}

#[test]
fn usage_without_terms() {
    for args in [&[][..], &["--long", "--color=always"][..]] {
        let result = invoke(args);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains("mod help-search <text>"), "{error}");
    }
}

#[test]
fn long_color() {
    let output = search(&["help-search", "--long", "--color=always"]);
    assert!(output.contains("mod \x1b[34mhelp-search\x1b[39m <text...> [--long]"));
    assert!(output.contains("Search built-in command descriptions and options."));
    let plain = search(&["help-search", "--long", "--no-color"]);
    assert!(!plain.contains('\x1b'));
    let clean = output.replace("\x1b[34m", "").replace("\x1b[39m", "");
    assert_eq!(clean, plain);
    let mixed = search(&["-l", "--color", "always", "HELP-SEARCH", "help"]);
    assert!(mixed.contains("mod \x1b[34mhelp-search\x1b[39m <text...>"));
    assert!(!search(&["--color=always", "exec"]).contains('\x1b'));
}

#[test]
fn upstream_markdown_search() {
    use std::fs;

    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let exe = bin.join(format!("mod{}", std::env::consts::EXE_SUFFIX));
    let source = env!("CARGO_BIN_EXE_mod");
    if fs::hard_link(source, &exe).is_err() {
        fs::copy(source, &exe).unwrap();
    }
    let content = root.path().join("share/mod/docs/content");
    for (file, body) in [
        (
            "dir1/npm-exec.md",
            "the exec command\nhelp has multiple lines of exec help\none of them references exec",
        ),
        (
            "dir2/npm-something.md",
            "another\ncommand you run\nthat\nreferences exec\nand has multiple lines\nwith no matches\nthat will be ignored\nand another line\nthat does have exec as well",
        ),
        (
            "dir2/npm-run.md",
            "the scripted run command runs scripts\nand has lines\nsome of which dont match the string run\nor script\nscript",
        ),
        (
            "dir2/npm-install.md",
            "does a thing in a script\nif a thing does not exist in a thing you run\nto install it and run it maybe in a script",
        ),
        (
            "dir3/npm-help.md",
            "will run the `help-search` command if you need to run it to help you search",
        ),
        (
            "dir3/npm-help-search.md",
            "is the help search command\nthat you get if you run help-search",
        ),
        ("dir3/npm-useless.md", "exec\nexec"),
        ("dir3/npm-more-useless.md", "exec exec"),
        ("dir3/npm-extra-useless.md", "exec\nexec\nexec"),
    ] {
        let path = content.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("---\ntitle: metadata\n---\n{body}\n")).unwrap();
    }
    let run = |args: &[&str]| {
        let out = Command::new(&exe)
            .current_dir(root.path())
            .env("HOME", root.path())
            .env("USERPROFILE", root.path())
            .arg("help-search")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let short = run(&["exec"]);
    assert!(short.starts_with("Top hits for \"exec\""));
    let rows: Vec<_> = short.lines().skip(2).take(5).collect();
    assert!(rows[0].starts_with("mod help exec "));
    assert!(rows[0].ends_with("exec:3"));
    assert!(rows[1].starts_with("mod help extra-useless "));
    assert!(rows[2].starts_with("mod help something "));
    assert!(rows[3].starts_with("mod help useless "));
    assert!(rows[4].starts_with("mod help more-useless "));
    assert!(rows.iter().all(|row| row.len() == 80));
    let multi = run(&["run", "script"]);
    assert!(multi.contains("run:3 script:4"), "{multi}");
    let long = run(&["--long", "exec"]);
    assert!(long.contains("has multiple lines of exec help"));
    assert!(long.contains("references exec\nand has multiple lines"));
    assert!(!long.contains("that does have exec as well"));
    let color = run(&["--long", "--color=always", "help-search"]);
    assert!(color.contains("\x1b[34mhelp-search\x1b[39m"));
    assert_eq!(
        run(&["metadata"]).trim(),
        "No matches in help for: metadata"
    );

    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let script = r#"
            const [oracle, root] = process.argv.slice(1)
            const fs = require('node:fs')
            const path = require('node:path')
            const command = path.resolve(path.dirname(oracle), '../lib/commands/help-search.js')
            const search = Object.create(require(command).prototype)
            const files = fs.readdirSync(root, { recursive: true })
                .filter(name => name.endsWith('.md')).sort().map(name => path.join(root, name))
            search.readFiles(files).then(async contents => {
                const data = Object.fromEntries(files.map(file => [file, contents[file]]))
                const expected = []
                for (const terms of [['exec'], ['run', 'script']]) {
                    const results = await search.searchFiles(terms, data)
                    for (const long of [false, true]) {
                        search.npm = { config: { get: () => long }, chalk: { blue: s => s } }
                        expected.push(search.formatResults(terms, results)
                            .replace(/^npm help /gm, 'mod help ') + '\n')
                    }
                }
                console.log(JSON.stringify(expected))
            })
        "#;
        let out = Command::new("node")
            .args(["-e", script])
            .arg(oracle)
            .arg(content)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let expected: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            expected,
            [short, long, multi, run(&["--long", "run", "script"])]
        );
    }
}

#[test]
fn help_search_omits_cli_flags_until_the_literal_separator() {
    let normal = search(&["exec"]);
    assert_eq!(
        search(&["--silent", "--json", "--long", "false", "exec"]),
        normal
    );
    assert_eq!(
        search(&["--loglevel", "error", "--json", "false", "exec"]),
        normal
    );
    let literal = search(&["--", "--json"]);
    assert!(literal.starts_with("Top hits for \"--json\""), "{literal}");
    let out = invoke(&["--silent", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "EUSAGE");
    assert!(
        report["error"]["summary"]
            .as_str()
            .unwrap()
            .starts_with("Search npm help documentation\n\nUsage:\nmod help-search <text>")
    );
}
