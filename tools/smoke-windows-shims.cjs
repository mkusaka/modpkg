// npm/cli test/bin/windows-shims.js, adapted for npm's generated mod wrappers.
// Called inside the disposable smoke-npm.sh package. No ambient global prefix.
'use strict'
const assert = require('node:assert/strict')
const { spawnSync } = require('node:child_process')
const { readFileSync } = require('node:fs')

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
  [['exec', '--offline', '--cache=cache', '--', './tool', 'a=1,b=2,c=3'], '["a=1,b=2,c=3"]', 0],
  [['run', 'fail', '--silent'], '', 17],
]

for (const shell of ['cmd.exe', 'powershell.exe', 'pwsh.exe']) {
  for (const [args, stdout, status] of cases) {
    // All inputs are fixed literals. Keep them independent of the user's
    // account profile, global package directory and installation path.
    const cmd = shell === 'cmd.exe'
    const words = args.map(arg => '"' + arg + '"').join(' ')
    const invocation = cmd
      ? ['/d', '/s', '/c', '.\\node_modules\\.bin\\mod.cmd ' + words]
      : ['-NoProfile', '-NonInteractive', '-Command',
        '& ".\\node_modules\\.bin\\mod.ps1" ' + words + '; exit $LASTEXITCODE']
    const result = spawnSync(shell, invocation, {
      encoding: 'utf8',
      timeout: 30000,
      windowsVerbatimArguments: cmd,
      env: { ...process.env, npm_config_offline: 'true', npm_config_update_notifier: 'false' },
    })
    const context = shell + ' ' + args.join(' ')
    if (result.error) throw result.error
    assert.equal(result.signal, null, context)
    assert.equal(result.status, status, context + '\n' + result.stderr)
    assert.equal(result.stdout.trim(), stdout, context)
    assert.equal(result.stderr.trim(), '', context)
  }
}
