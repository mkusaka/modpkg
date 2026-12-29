//! Node launcher templates from npm/cmd-shim v9.0.2, bundled by npm 12.2.3.
//! Copyright (c) npm, Inc. and Contributors. See LICENSE.cmd-shim.
//! Keep shell LF and batch CRLF explicit across checkout platforms.

use std::path::Path;

pub(super) fn for_source(package: &Path, source: &Path, target: &str) -> [String; 3] {
    let args = node_args(package, source).unwrap_or_default();
    render(target, &args)
}

// cmd-shim/lib/index.js forwards interpreter arguments to each shell.
// Only emit known literal switches. Do not interpolate arbitrary source text.
fn node_args(package: &Path, source: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader, Read};
    let source = source.canonicalize().ok()?;
    if !source.starts_with(package.canonicalize().ok()?) || !source.is_file() {
        return None;
    }
    let file = std::fs::File::open(source).ok()?;
    // cmd-shim trims the entire UTF-8 source before taking its first line.
    // Count any BOM and blank lines against the same bounded read.
    fn js_space(c: char) -> bool {
        c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
    }
    let mut input = BufReader::new(file).take(2048);
    let mut line = String::new();
    let line = loop {
        line.clear();
        let read = input.read_line(&mut line).ok()?;
        if read == 0 || (input.limit() == 0 && !line.ends_with('\n')) {
            return None;
        }
        let first = line.trim_matches(js_space);
        if !first.is_empty() {
            break first.strip_prefix("#!")?.trim_start_matches(js_space);
        }
    };
    // cmd-shim v9.0.2 uses JS whitespace after env and -S, but only
    // spaces and tabs delimit the interpreter from its arguments.
    fn after_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
        let rest = line.strip_prefix(word)?;
        rest.starts_with(js_space)
            .then(|| rest.trim_start_matches(js_space))
    }
    let line = match after_word(line, "/usr/bin/env") {
        Some(rest) => after_word(rest, "-S").unwrap_or(rest),
        None => line,
    };
    let (program, rest) = line.split_once([' ', '\t'])?;
    if program != "node" {
        return None;
    }
    let args = rest.trim_matches([' ', '\t']);
    permitted_args(args).then(|| args.to_owned())
}

fn permitted_args(args: &str) -> bool {
    args.split([' ', '\t']).all(|arg| {
        matches!(
            arg,
            "" | "--enable-source-maps" | "--trace-warnings" | "--trace-deprecation"
        )
    })
}

// Read the first invocation, then regenerate every occurrence to reject
// partial edits, including inconsistent PowerShell pipeline branches.
pub(super) fn launcher_target(text: &str, index: usize) -> Option<String> {
    let template = [SHELL, BATCH, POWERSHELL].get(index).copied()?;
    let (prefix, rest) = template.split_once("NODE_ARGS")?;
    let (separator, _) = rest.split_once("NODE_BIN_SCRIPT")?;
    let (args, command) = text.strip_prefix(prefix)?.split_once(separator)?;
    if args.len() >= 2048 || args != args.trim_matches([' ', '\t']) || !permitted_args(args) {
        return None;
    }
    let (target, _) = command.split_once('"')?;
    let normalized = target.replace('\\', "/");
    (render(&normalized, args)[index] == text).then_some(normalized)
}

#[cfg(test)]
pub(super) fn scripts(target: &str) -> [String; 3] {
    render(target, "")
}

fn render(target: &str, args: &str) -> [String; 3] {
    let posix = target.replace('\\', "/");
    let windows = target.replace('/', "\\");
    [
        SHELL
            .replace("NODE_ARGS", args)
            .replace("NODE_BIN_SCRIPT", &posix),
        BATCH
            .replace("NODE_ARGS", args)
            .replace("NODE_BIN_SCRIPT", &windows),
        POWERSHELL
            .replace("NODE_ARGS", args)
            .replace("NODE_BIN_SCRIPT", &posix),
    ]
}

const SHELL: &str = concat!(
    "#!/bin/sh\n",
    "basedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\n",
    "basedir_win=\"$basedir\"\n",
    "\n",
    "case `uname -a` in\n",
    "  *CYGWIN*|*MINGW*|*MSYS*)\n",
    "    if command -v cygpath > /dev/null 2>&1; then\n",
    "      basedir_win=`cygpath -w \"$basedir\"`\n",
    "    fi\n",
    "  ;;\n",
    "  *WSL2*)\n",
    "    if command -v wslpath > /dev/null 2>&1; then\n",
    "      basedir_win=\"$(wslpath -w \"$basedir\" 2> /dev/null)\"\n",
    "      if [ $? -ne 0 ] || [ -z \"$basedir_win\" ]; then\n",
    "        echo \"Error: wslpath failed to convert path. ",
    "WSL environment may be misconfigured.\" >&2\n",
    "        exit 1\n",
    "      fi\n",
    "    fi\n",
    "  ;;\n",
    "esac\n",
    "\n",
    "PROG_EXE=\"$basedir/node.exe\"\n",
    "if ! [ -x \"$PROG_EXE\" ]; then\n",
    "  PROG_EXE=\"$basedir/node\"\n",
    "  if ! [ -x \"$PROG_EXE\" ]; then\n",
    "    PROG_EXE=node\n",
    "    if ! [ -x \"$PROG_EXE\" ]; then\n",
    "      PROG_EXE=node.exe\n",
    "    fi\n",
    "  fi\n",
    "fi\n",
    "\n",
    "exec \"$PROG_EXE\" NODE_ARGS \"$basedir_win/NODE_BIN_SCRIPT\" \"$@\"\n",
);

const BATCH: &str = concat!(
    "@ECHO off\r\n",
    "GOTO start\r\n",
    ":find_dp0\r\n",
    "SET dp0=%~dp0\r\n",
    "EXIT /b\r\n",
    ":start\r\n",
    "SETLOCAL\r\n",
    "CALL :find_dp0\r\n",
    "\r\n",
    "IF EXIST \"%dp0%\\node.exe\" (\r\n",
    "  SET \"_prog=%dp0%\\node.exe\"\r\n",
    ") ELSE (\r\n",
    "  SET \"_prog=node\"\r\n",
    ")\r\n",
    "\r\n",
    "endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & ",
    "set PATHEXT=%PATHEXT:;.JS;=;% & \"%_prog%\" NODE_ARGS \"%dp0%\\NODE_BIN_SCRIPT\" %*\r\n",
);

const POWERSHELL: &str = concat!(
    "#!/usr/bin/env pwsh\n",
    "$basedir=Split-Path $MyInvocation.MyCommand.Definition -Parent\n",
    "\n",
    "$exe=\"\"\n",
    "if ($PSVersionTable.PSVersion -lt \"6.0\" -or $IsWindows) {\n",
    "  # Fix case when both the Windows and Linux builds of Node\n",
    "  # are installed in the same directory\n",
    "  $exe=\".exe\"\n",
    "}\n",
    "$ret=0\n",
    "if (Test-Path \"$basedir/node$exe\") {\n",
    "  # Support pipeline input\n",
    "  if ($MyInvocation.ExpectingInput) {\n",
    "    $input | & \"$basedir/node$exe\" NODE_ARGS \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  } else {\n",
    "    & \"$basedir/node$exe\" NODE_ARGS \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  }\n",
    "  $ret=$LASTEXITCODE\n",
    "} else {\n",
    "  # Support pipeline input\n",
    "  if ($MyInvocation.ExpectingInput) {\n",
    "    $input | & \"node$exe\" NODE_ARGS \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  } else {\n",
    "    & \"node$exe\" NODE_ARGS \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  }\n",
    "  $ret=$LASTEXITCODE\n",
    "}\n",
    "exit $ret\n",
);

// npm/cli test/bin/windows-shims.js:43,50,57. Compare generated launchers
// as bytes so that quoting, argument handling and line endings are covered.
#[cfg(test)]
mod tests {
    use super::scripts;

    #[test]
    fn pass_only_known_node_switches_to_all_three_shells() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("tool.js");
        let switches = "--enable-source-maps --trace-warnings";
        let target = "../tool/NODE_ARGS.js";
        let program = format!("#!/usr/bin/env -S node {switches}\r\nconsole.log(1)");
        std::fs::write(&source, program).unwrap();
        let [sh, cmd, ps1] = super::for_source(root.path(), &source, target);
        assert!(sh.contains(&format!(
            "\"$PROG_EXE\" {switches} \"$basedir_win/{target}\""
        )));
        assert!(cmd.contains(&format!(
            "\"%_prog%\" {switches} \"%dp0%\\..\\tool\\NODE_ARGS.js\""
        )));
        assert_eq!(ps1.matches(switches).count(), 4);
        for first in ["node --trace-warnings --unknown", "other --trace-warnings"] {
            std::fs::write(&source, format!("#!/usr/bin/env {first}\n")).unwrap();
            assert_eq!(
                super::for_source(root.path(), &source, target),
                scripts(target)
            );
        }
    }

    #[test]
    fn node_switches_preserve_separators_and_require_exact_program_names() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("tool.js");
        let flags = "--trace-deprecation\t--enable-source-maps";
        for line in [
            "node\t",
            "/usr/bin/env   node\t",
            "/usr/bin/env\t-S\t node  ",
            "/usr/bin/env\u{a0}node ",
            "/usr/bin/env\u{feff}-S\u{2003}node ",
        ] {
            std::fs::write(&source, format!("#!{line}{flags}\r\n")).unwrap();
            assert_eq!(
                super::node_args(root.path(), &source).as_deref(),
                Some(flags)
            );
        }
        for line in [
            "node2 ",
            "/usr/bin/env-S node ",
            "/usr/bin/env -Snode ",
            "/usr/bin/env\u{85}node ",
            "/usr/bin/env node\u{a0}",
        ] {
            std::fs::write(&source, format!("#!{line}{flags}\n")).unwrap();
            assert!(super::node_args(root.path(), &source).is_none());
        }
    }

    #[test]
    fn cmd_shim_trims_leading_whitespace_within_the_source_limit() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("tool.js");
        let target = "../pkg/tool.js";
        let flags = "--enable-source-maps\t--trace-deprecation";
        let render = |prefix: &str| {
            let line = format!("{prefix}#!/usr/bin/env -S node {flags}\r\n");
            std::fs::write(&source, line).unwrap();
            super::for_source(root.path(), &source, target)
        };
        for prefix in ["\u{feff}", " \t", "\r\n \n\t"] {
            let scripts = render(prefix);
            assert_eq!(scripts, super::render(target, flags));
            for (index, script) in scripts.iter().enumerate() {
                let old = super::launcher_target(script, index);
                assert_eq!(old.as_deref(), Some(target));
            }
        }
        assert_eq!(render("word\n"), scripts(target));
        assert_eq!(render(&"\n".repeat(2048)), scripts(target));
        // cmd-shim v9.0.2 test/basic.js: shebang with env -S at the read boundary.
        let len = format!("#!/usr/bin/env -S node {flags}\r\n").len();
        let padding = " ".repeat(2048 - len);
        assert_eq!(render(&padding), super::render(target, flags));
        assert_eq!(render(&format!("{padding} ")), scripts(target));
    }

    fn only_entry_name_changes(index: usize) {
        let npm = &scripts("../npm/bin/npm-cli.js")[index];
        let npx = &scripts("../npm/bin/npx-cli.js")[index];
        let native = &scripts("../@modpkg/cli/bin/mod.cjs")[index];
        let separator = if index == 1 { "\\" } else { "/" };
        let path = |target: &str| target.replace('/', separator);
        let from = path("../npm/bin/npm-cli.js");
        assert!(npm.contains(&from));
        assert_eq!(
            npm.replace(&from, &path("../@modpkg/cli/bin/mod.cjs")),
            *native
        );
        assert_eq!(npm.len(), npx.len());
        let mut changed = 0;
        for (a, b) in npm.bytes().zip(npx.bytes()) {
            if a != b {
                assert_eq!(
                    (a.to_ascii_uppercase(), b.to_ascii_uppercase()),
                    (b'M', b'X')
                );
                changed += 1;
            }
        }
        assert_eq!(changed, npm.matches(&from).count());
    }

    #[test]
    fn bash_shim_contents() {
        only_entry_name_changes(0);
    }

    #[test]
    fn cmd_shim_contents() {
        only_entry_name_changes(1);
    }

    #[test]
    fn pwsh_shim_contents() {
        only_entry_name_changes(2);
    }
}
