#!/usr/bin/env bash
# Exercise the same npm entry point on Linux, macOS and Windows Git Bash.
set -euo pipefail
# Local runs use the installed npm. CI passes its pinned npm-cli.js.
packer=(npm)
if (( $# )); then
  oracle=$(node -p 'require("node:path").resolve(process.argv[1])' -- "$1")
  packer=(node "$oracle")
  actual=$("${packer[@]}" --version)
  if [[ "$actual" != 12.2.3 ]]; then
    echo "Expected npm 12.2.3, got $actual" >&2
    exit 1
  fi
  echo "Packaging smoke test with npm $actual"
fi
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
  printf '%s\n' '{"name":"modpkg-smoke","version":"1.2.3","scripts":{"check":"node check.cjs","test":"node args.cjs","fail":"node fail.cjs"}}' > package.json
  printf '%s\n' 'require("node:assert/strict").equal(process.argv[2], "two words")' > check.cjs
  printf '%s\n' 'console.log(JSON.stringify(process.argv.slice(2)))' > args.cjs
  printf '%s\n' 'process.exitCode = 17' > fail.cjs
  mkdir tool
  printf '%s\n' '{"name":"local-tool","version":"1.0.0","bin":"args.cjs"}' > tool/package.json
  cp args.cjs tool/args.cjs
  "${packer[@]}" pack --offline --ignore-scripts ../cli ../native
  "${packer[@]}" install --offline --ignore-scripts --no-audit --no-fund --no-save ./*.tgz
  cli=node_modules/.bin/mod
  export npm_config_offline=true npm_config_update_notifier=false
  node ../../../tools/smoke-launcher.cjs
  test -f node_modules/@modpkg/cli/bin/node-gyp-bin/node-gyp
  test -f node_modules/@modpkg/cli/bin/node-gyp-bin/node-gyp.cmd
  test "$("$cli" --version)" = "$version"
  test "$("$cli" pkg get version)" = '1.2.3'
  "$cli" run check -- "two words"
  # Exercise the same shim by name and by absolute path, including Git Bash.
  export PATH="$PWD/node_modules/.bin:$PATH"
  for entry in mod "$PWD/$cli"; do
    test "$("$entry" --version)" = "$version"
    test "$("$entry" test --silent)" = '[]'
    test "$("$entry" test --silent -- hello -p1 world -p2 "hello world" --q1=hello world --q2="hello world")" = \
      '["hello","-p1","world","-p2","hello world","--q1=hello","world","--q2=hello world"]'
    test "$("$entry" test --silent -- a=1,b=2,c=3)" = '["a=1,b=2,c=3"]'
    test "$("$entry" test --silent -- --prefix "two words" --usage)" = '["--prefix","two words","--usage"]'
    test "$("$entry" exec --offline --cache=cache -- ./tool a=1,b=2,c=3)" = '["a=1,b=2,c=3"]'
    status=0
    "$entry" run fail --silent || status=$?
    test "$status" = 17
  done
  if [[ "${RUNNER_OS:-}" == Windows || -f "$cli.cmd" ]]; then
    node ../../../tools/smoke-windows-shims.cjs "$version"
  fi
  if "$cli" run missing-script; then
    echo 'The CLI launcher lost the failing exit code.' >&2
    exit 1
  fi
)
