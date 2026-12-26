'use strict'
// Prepare the host packages for local packaging tests. Never publishes.
const fs = require('node:fs')
const path = require('node:path')
const { platform, arch } = process
const libc = platform === 'linux'
  ? (process.report.getReport().header.glibcVersionRuntime ? 'glibc' : 'musl')
  : undefined
const suffix = libc ? (libc === 'glibc' ? '-gnu' : '-musl') : (platform === 'win32' ? '-msvc' : '')
const name = '@modpkg/cli-' + platform + '-' + arch + suffix
const root = path.resolve(__dirname, '..')
const staging = path.join(root, 'target', 'npm')
const cli = path.join(staging, 'cli')
const native = path.join(staging, 'native')
const metadata = require('../npm/cli/package.json')
if (!metadata.optionalDependencies[name]) throw Error('Unsupported host ' + name)
fs.mkdirSync(native, { recursive: true })
fs.cpSync(path.join(root, 'npm/cli'), cli, { recursive: true })
fs.copyFileSync(path.join(root, 'LICENSE'), path.join(cli, 'LICENSE'))
const bin = platform === 'win32' ? 'mod.exe' : 'mod'
const source = path.resolve(process.argv[2])
if (require('node:child_process').execFileSync(source, ['--version'], { encoding: 'utf8' }).trim() !== metadata.version) {
  throw Error('Binary version does not match npm package')
}
fs.copyFileSync(source, path.join(native, bin))
fs.chmodSync(path.join(native, bin), 0o755)
fs.writeFileSync(path.join(native, 'package.json'), JSON.stringify({
  name, version: metadata.version, os: [platform], cpu: [arch],
  libc: libc && [libc], license: 'SEE LICENSE IN NOTICES', files: [bin, 'NOTICES']
}, null, 2))
const notices = ['LICENSE']
for (const dir of fs.readdirSync(path.join(root, 'crates'))) {
  for (const file of fs.readdirSync(path.join(root, 'crates', dir))) {
    if (file.startsWith('LICENSE')) notices.push('crates/' + dir + '/' + file)
  }
}
fs.writeFileSync(path.join(native, 'NOTICES'), notices.map(f => f + '\n' + fs.readFileSync(path.join(root, f), 'utf8')).join('\n'))
