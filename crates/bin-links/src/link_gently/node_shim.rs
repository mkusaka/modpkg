//! Node launcher templates from npm/cmd-shim v9.0.2, bundled by npm 12.2.3.
//! Copyright (c) npm, Inc. and Contributors. See LICENSE.cmd-shim.
//! Keep shell LF and batch CRLF explicit across checkout platforms.

pub(super) fn scripts(target: &str) -> [String; 3] {
    let posix = target.replace('\\', "/");
    let windows = target.replace('/', "\\");
    [
        SHELL.replace("NODE_BIN_SCRIPT", &posix),
        BATCH.replace("NODE_BIN_SCRIPT", &windows),
        POWERSHELL.replace("NODE_BIN_SCRIPT", &posix),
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
    "exec \"$PROG_EXE\"  \"$basedir_win/NODE_BIN_SCRIPT\" \"$@\"\n",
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
    "set PATHEXT=%PATHEXT:;.JS;=;% & \"%_prog%\"  \"%dp0%\\NODE_BIN_SCRIPT\" %*\r\n",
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
    "    $input | & \"$basedir/node$exe\"  \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  } else {\n",
    "    & \"$basedir/node$exe\"  \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  }\n",
    "  $ret=$LASTEXITCODE\n",
    "} else {\n",
    "  # Support pipeline input\n",
    "  if ($MyInvocation.ExpectingInput) {\n",
    "    $input | & \"node$exe\"  \"$basedir/NODE_BIN_SCRIPT\" $args\n",
    "  } else {\n",
    "    & \"node$exe\"  \"$basedir/NODE_BIN_SCRIPT\" $args\n",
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
