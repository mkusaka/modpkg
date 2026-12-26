#!/usr/bin/env bash
# Exercise the same npm entry point on Linux, macOS and Windows Git Bash.
set -euo pipefail
bin=target/debug/mod
if [[ "${RUNNER_OS:-}" == Windows || -f "$bin.exe" ]]; then
  bin=target/debug/mod.exe
fi
node tools/stage-npm.cjs "$bin"
version=$("$bin" --version)
smoke=$(mktemp -d target/npm/smoke.XXXXXXXX)
trap 'rm -rf -- "$smoke"' EXIT
(
  cd "$smoke"
  printf '%s\n' '{"name":"modpkg-smoke","version":"1.2.3","scripts":{"check":"node check.cjs"}}' > package.json
  printf '%s\n' 'require("node:assert/strict").equal(process.argv[2], "two words")' > check.cjs
  npm pack --offline --ignore-scripts ../cli ../native
  npm install --offline --ignore-scripts --no-audit --no-fund --no-save ./*.tgz
  cli=node_modules/.bin/mod
  test "$("$cli" --version)" = "$version"
  test "$("$cli" pkg get version)" = '1.2.3'
  "$cli" run check -- "two words"
  if "$cli" run missing-script; then
    echo 'The CLI launcher lost the failing exit code.' >&2
    exit 1
  fi
)
