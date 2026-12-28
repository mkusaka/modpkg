// npm/cli test/bin/windows-shims.js, adapted for npm's generated mod wrappers.
// Called inside the disposable smoke-npm.sh package. No ambient global prefix.
'use strict'
const assert = require('node:assert/strict')
const { spawnSync } = require('node:child_process')
const { readFileSync } = require('node:fs')
const { resolve } = require('node:path')

assert.equal(process.platform, 'win32')
// mod has one launcher. Check that npm generated all three entry points
// for that same file and that every branch forwards the argument array.
const manifest = JSON.parse(readFileSync('node_modules/@modpkg/cli/package.json', 'utf8'))
assert.equal(manifest.bin.mod, 'bin/mod.cjs')
for (const [suffix, tail] of [['', '"$@"'], ['.cmd', '%*'], ['.ps1', '$args']]) {
  const name = 'node_modules/.bin/mod' + suffix
  const content = readFileSync(name, 'utf8').replaceAll('\\', '/')
  const commands = content.split(/\r?\n/).filter(line => line.includes('.cjs'))
  assert.ok(commands.length, name)
  for (const command of commands) {
    assert.ok(command.includes('../@modpkg/cli/' + manifest.bin.mod + '"'), command)
    assert.ok(command.trimEnd().endsWith(tail), command)
  }
}

const version = process.argv[2]
const argv = ['hello', '-p1', 'world', '-p2', 'hello world', '--q1=hello', 'world', '--q2=hello world']
const cases = [
  [['--version'], version, 0],
  [['test', '--silent'], '[]', 0],
  [['test', '--silent', '--', ...argv], JSON.stringify(argv), 0],
  [['test', '--silent', '--', 'a=1,b=2,c=3'], '["a=1,b=2,c=3"]', 0],
  [['test', '--silent', '--', '--prefix', 'two words', '--usage'], '["--prefix","two words","--usage"]', 0],
  [['exec', '--offline', '--cache=cache', '--', './tool', 'a=1,b=2,c=3'], '["a=1,b=2,c=3"]', 0,
    'mod notice run modpkg-smoke@1.2.3 npx\nmod notice run ^"local-tool^" a=1,b=2,c=3'],
  [['exec', '--silent', '--offline', '--cache=cache', '--', './tool', 'a=1,b=2,c=3'], '["a=1,b=2,c=3"]', 0],
  [['run', 'fail', '--silent'], '', 17],
]

for (const shell of ['cmd.exe', 'powershell.exe', 'pwsh.exe']) {
  const cmd = shell === 'cmd.exe'
  const shim = cmd ? 'mod.cmd' : 'mod.ps1'
  const direct = '.\\node_modules\\.bin\\' + shim
  const run = command => {
    const invocation = cmd
      ? ['/d', '/s', '/c', command]
      : ['-NoProfile', '-NonInteractive', '-Command', command]
    const result = spawnSync(shell, invocation, {
      encoding: 'utf8',
      timeout: 30000,
      windowsVerbatimArguments: cmd,
      env: { ...process.env, npm_config_offline: 'true', npm_config_update_notifier: 'false' },
    })
    if (result.error) throw result.error
    assert.equal(result.signal, null, shell)
    return result
  }

  // smoke-npm.sh prepends the disposable .bin directory to PATH. Check
  // shell lookup before invoking a short name so a global shim cannot pass.
  const lookup = run(cmd ? 'where.exe mod.cmd' : '(Get-Command mod.ps1 -ErrorAction Stop).Path')
  assert.equal(lookup.status, 0, shell + '\n' + lookup.stderr)
  const first = lookup.stdout.trim().split(/\r?\n/)[0]
  assert.equal(first.toLowerCase(), resolve(direct).toLowerCase(), shell)

  for (const entry of [shim, direct]) {
    for (const [args, stdout, status, stderr = ''] of cases) {
      // All inputs are fixed literals. No user path enters the shell command.
      const words = args.map(arg => '"' + arg + '"').join(' ')
      const result = run(cmd
        ? entry + ' ' + words
        : '& "' + entry + '" ' + words + '; exit $LASTEXITCODE')
      const context = shell + ' ' + entry + ' ' + args.join(' ')
      assert.equal(result.status, status, context + '\n' + result.stderr)
      assert.equal(result.stdout.trim(), stdout, context)
      assert.equal(result.stderr.trim().replaceAll('\r\n', '\n'), stderr, context)
    }
  }
}
