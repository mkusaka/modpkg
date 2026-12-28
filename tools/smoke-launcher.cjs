// Native distribution counterpart of npm/cli test/bin/npm-shim.js.
// mod resolves its host package, never a global npm or npx installation.
'use strict'
const assert = require('node:assert/strict')
const child = require('node:child_process')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')

const launcher = path.resolve('node_modules/@modpkg/cli/bin/mod.cjs')
const native = JSON.parse(fs.readFileSync('../native/package.json', 'utf8'))
const binary = process.platform === 'win32' ? 'mod.exe' : 'mod'
const expected = fs.realpathSync(path.resolve('node_modules', native.name, binary))

// Observe the literal install arguments at the native boundary. Do not run
// an installation or rely on an intervening shell to preserve empty strings.
const args = ['install', '--save-dev', 'a b', '']
const calls = []
const { argv, exitCode } = process
const { spawnSync } = child
try {
  process.argv = [process.execPath, launcher, ...args]
  child.spawnSync = (file, values, options) => {
    // Never include the inherited environment in an assertion diff.
    const { env, ...rest } = options
    assert.ok(env.MODPKG_LAUNCHER_NODE_VERSION === process.version)
    assert.ok(Object.keys(process.env).every(key =>
      key === 'MODPKG_LAUNCHER_NODE_VERSION' || env[key] === process.env[key]))
    calls.push([file, values, rest])
    return { status: 17 }
  }
  require(launcher)
  assert.deepEqual(calls, [[expected, args, { stdio: 'inherit' }]])
  assert.equal(process.exitCode, 17)
} finally {
  process.argv = argv
  process.exitCode = exitCode
  child.spawnSync = spawnSync
}

// A standalone copy models installation without optional dependencies.
// Keep this outside the smoke project's node_modules search hierarchy.
const isolated = fs.mkdtempSync(path.join(os.tmpdir(), 'mod launcher '))
try {
  const copy = path.join(isolated, 'bin', 'mod.cjs')
  for (let dir = isolated; ; dir = path.dirname(dir)) {
    assert.equal(fs.existsSync(path.join(dir, 'node_modules', native.name)), false,
      'Temporary directory already has access to the native package')
    if (path.dirname(dir) === dir) break
  }
  fs.cpSync(path.dirname(launcher), path.dirname(copy), { recursive: true })
  fs.copyFileSync(path.resolve(path.dirname(launcher), '../package.json'),
    path.join(isolated, 'package.json'))
  const result = spawnSync(process.execPath, ['--no-global-search-paths', copy, '--version'], {
    cwd: isolated,
    encoding: 'utf8',
    timeout: 30000,
    env: { ...process.env, NODE_OPTIONS: '', NODE_PATH: '', npm_config_offline: 'true' },
  })
  if (result.error) throw result.error
  assert.equal(result.signal, null)
  assert.equal(result.status, 1, result.stderr)
  assert.equal(result.stdout, '')
  assert.equal(result.stderr.trim(),
    'Missing native binary for ' + native.name + '. Install with optional dependencies enabled.')
} finally {
  fs.rmSync(isolated, { recursive: true, force: true })
}
