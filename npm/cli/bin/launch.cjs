'use strict'
const { spawnSync } = require('child_process')
const { platform, arch } = process
const libc = platform === 'linux'
  ? (process.report.getReport().header.glibcVersionRuntime ? '-gnu' : '-musl')
  : platform === 'win32' ? '-msvc' : ''
const pkg = '@modpkg/cli-' + platform + '-' + arch + libc
let binary
try {
  binary = require.resolve(pkg + (platform === 'win32' ? '/mod.exe' : '/mod'))
} catch {
  console.error('Missing native binary for ' + pkg + '. Install with optional dependencies enabled.')
  process.exit(1)
}
const result = spawnSync(binary, process.argv.slice(2), {
  stdio: 'inherit',
  env: { ...process.env, MODPKG_LAUNCHER_NODE_VERSION: process.version },
})
if (result.error) throw result.error
if (result.signal) process.kill(process.pid, result.signal)
else process.exitCode = result.status
