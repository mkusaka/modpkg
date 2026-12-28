// Real registry smoke test using the pinned npm oracle. All writes are temporary.
'use strict'
const { mkdtempSync, mkdirSync, rmSync, readFileSync, writeFileSync, existsSync } = require('node:fs')
const { lstatSync, readdirSync, readlinkSync } = require('node:fs')
const { createHash } = require('node:crypto')
const { tmpdir } = require('node:os')
const { join, resolve } = require('node:path')
const { execFileSync } = require('node:child_process')
const assert = require('node:assert/strict')
const [mod, npm] = process.argv.slice(2).map(p => resolve(p))
const base = mkdtempSync(join(tmpdir(), 'modpkg-interop-'))
const cwd = join(base, 'application')
mkdirSync(cwd)
const env = { ...process.env, npm_config_cache: join(cwd, 'cache'), npm_config_audit: 'false',
  npm_config_fund: 'false', npm_config_update_notifier: 'false' }
const run = (file, ...args) => execFileSync(file, args, { cwd, env, stdio: 'inherit', timeout: 150000 })
const oracle = (...args) => run(process.execPath, npm, ...args)
const write = (file, content) => writeFileSync(join(cwd, file), content)
// Include directories, launchers and the hidden lock. Keep symlink text
// instead of following it and report the first mismatched path explicitly.
function treeEntries (root, start) {
  const entries = new Map()
  function visit (path) {
    const full = join(root, path)
    const stat = lstatSync(full)
    const mode = stat.mode & 0o7777
    if (stat.isDirectory()) {
      entries.set(path, ['directory', mode])
      for (const name of readdirSync(full).sort()) visit(join(path, name))
    } else if (stat.isSymbolicLink()) {
      entries.set(path, ['link', mode, readlinkSync(full)])
    } else {
      assert(stat.isFile(), path)
      const hash = createHash('sha256').update(readFileSync(full)).digest('hex')
      entries.set(path, ['file', mode, stat.size, hash])
    }
  }
  visit(start)
  return entries
}

function installed (root) {
  const entries = treeEntries(root, 'node_modules')
  assert(entries.has(join('node_modules', '.package-lock.json')))
  return entries
}

function compareInstalled (stage, actual, expected) {
  for (const [path, metadata] of expected) {
    assert.deepEqual(actual.get(path), metadata, stage + ': ' + path)
  }
  for (const path of actual.keys()) assert(expected.has(path), stage + ': unexpected ' + path)
  const details = expected.has(join('node_modules', '.package-lock.json'))
    ? ' installed entries including hidden lock' : ' extracted entries'
  console.log(stage + ': matched ' + expected.size + details)
}

const snapshot = () => ['package.json', 'package-lock.json'].map(file => readFileSync(join(cwd, file)))
try {
  write('package.json', JSON.stringify({name: 'fixture', version: '1.0.0',
    dependencies: {react: '18.3.1', 'react-dom': '18.3.1'}, devDependencies: {typescript: '5.8.3'},
    scripts: {test: 'node render.cjs', build: 'tsc index.ts'}}))
  write('render.cjs', `
    const React = require('react')
    const { renderToStaticMarkup } = require('react-dom/server')
    require('node:assert/strict').equal(
      renderToStaticMarkup(React.createElement('h1', null, 'Hello')), '<h1>Hello</h1>')
  `)
  write('index.ts', 'const answer: number = 42; if (answer !== 42) throw Error();')
  oracle('install', '--ignore-scripts')
  const before = snapshot()
  const react = installed(cwd)
  run(mod, 'install', '--ignore-scripts', '--offline')
  assert.deepEqual(snapshot(), before)
  compareInstalled('React incremental install', installed(cwd), react)
  run(mod, 'ci', '--ignore-scripts', '--offline', '--omit=dev')
  assert(!existsSync(join(cwd, 'node_modules/typescript')))
  run(mod, 'test')
  run(mod, 'ci', '--ignore-scripts', '--offline')
  run(mod, 'test')
  compareInstalled('React clean install', installed(cwd), react)
  run(mod, 'run', 'build')
  run(process.execPath, 'index.js')
  assert.deepEqual(snapshot(), before)
  run(mod, 'install', 'is-number@7.0.0', '--ignore-scripts')
  const after = snapshot()
  const edited = installed(cwd)
  oracle('ci', '--ignore-scripts', '--offline')
  assert.deepEqual(snapshot(), after)
  compareInstalled('npm replay of mod add', installed(cwd), edited)
  oracle('test')

  // Exercise empty peer maps, optional native dependencies and nested bins.
  write('package.json', JSON.stringify({name: 'server', version: '1.0.0',
    dependencies: {express: '5.1.0'}, devDependencies: {vite: '6.3.5'}}))
  write('index.html', '<script type="module" src="/entry.js"></script>')
  write('entry.js', 'document.title = "fixture"')
  oracle('install', '--ignore-scripts')
  const server = snapshot()
  const vite = installed(cwd)
  run(mod, 'ci', '--offline', '--ignore-scripts')
  compareInstalled('Express and Vite clean install', installed(cwd), vite)
  run(process.execPath, '-e', 'require("express")()')
  run(mod, 'install', '--offline', '--ignore-scripts')
  compareInstalled('Express and Vite incremental install', installed(cwd), vite)
  run(mod, 'exec', '--', 'vite', 'build')
  assert(existsSync(join(cwd, 'dist/index.html')))
  assert.deepEqual(snapshot(), server)

  // Resolve the same graph independently from npm's populated metadata cache.
  // Both package trees have the same basename, used for the outer lock name.
  const fresh = (dir, file, args) => {
    const root = join(base, dir, 'fresh')
    mkdirSync(root, { recursive: true })
    execFileSync(file, [...args, 'install', 'express@5.1.0', '--offline', '--ignore-scripts'],
      { cwd: root, env, stdio: 'inherit', timeout: 150000 })
    return ['package.json', 'package-lock.json', 'node_modules/.package-lock.json']
      .map(name => readFileSync(join(root, name)))
  }
  const expected = fresh('reference', process.execPath, [npm])
  assert.deepEqual(fresh('native', mod, []), expected)
  compareInstalled('Express fresh resolution', installed(join(base, 'native', 'fresh')),
    installed(join(base, 'reference', 'fresh')))
} finally {
  rmSync(base, { recursive: true, force: true })
}

// Exercise a full, public, non-varying packument. Both real clients must
// negotiate the same representation. No installed tree or lock is copied.
async function publicPackumentReplay () {
  const { createServer } = require('node:http')
  const { cpSync } = require('node:fs')
  const exec = require('node:util').promisify(require('node:child_process').execFile)
  const archive = readFileSync(join(__dirname, '../crates/pacote/tests/fixtures/abbrev-1.1.1.tgz'))
  const integrity = 'sha512-' + createHash('sha512').update(archive).digest('base64')
  const requests = []
  const server = createServer((req, res) => {
    requests.push([req.url, req.headers.accept, !!req.headers.authorization])
    if (req.url === '/abbrev') {
      res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'public, max-age=60' })
      res.end(JSON.stringify({
        name: 'abbrev',
        'dist-tags': { latest: '1.1.1' },
        versions: { '1.1.1': { name: 'abbrev', version: '1.1.1', dist: {
          tarball: registry + 'abbrev/-/abbrev-1.1.1.tgz', integrity,
        } } },
      }))
    } else if (req.url === '/abbrev/-/abbrev-1.1.1.tgz') {
      res.end(archive)
    } else {
      res.writeHead(404)
      res.end()
    }
  })
  const dir = mkdtempSync(join(tmpdir(), 'modpkg-public-replay-'))
  let registry
  try {
    await new Promise((resolve, reject) => {
      server.once('error', reject)
      server.listen(0, '127.0.0.1', resolve)
    })
    registry = 'http://127.0.0.1:' + server.address().port + '/'
    const install = async (label, native, source) => {
      const home = join(dir, label)
      const cwd = join(home, 'app')
      const cache = join(home, 'cache')
      mkdirSync(cwd, { recursive: true })
      const manifest = { name: 'app', version: '1.0.0', dependencies: { abbrev: '^1.0.0' } }
      writeFileSync(join(cwd, 'package.json'), JSON.stringify(manifest))
      const args = ['install', '--ignore-scripts', '--no-audit', '--no-fund',
        '--registry', registry, '--cache', cache, '--fetch-retries=0']
      if (source) {
        cpSync(source, cache, { recursive: true })
        args.push('--offline')
      }
      const env = { PATH: process.env.PATH, HOME: home, USERPROFILE: home, PREFIX: home,
        npm_config_userconfig: join(home, 'user.npmrc'), npm_config_globalconfig: join(home, 'global.npmrc'),
        npm_config_update_notifier: 'false', NO_PROXY: '127.0.0.1', no_proxy: '127.0.0.1' }
      await exec(native ? mod : process.execPath, native ? args : [npm, ...args], { cwd, env, timeout: 30000 })
      const files = ['package.json', 'package-lock.json', 'node_modules/.package-lock.json',
        'node_modules/abbrev/package.json', 'node_modules/abbrev/abbrev.js']
      return { cache, tree: installed(cwd), files: files.map(file => readFileSync(join(cwd, file))) }
    }
    const reference = await install('npm', false)
    const seed = await install('mod', true)
    assert.deepEqual(seed.files, reference.files)
    compareInstalled('Public metadata seed', seed.tree, reference.tree)
    assert.deepEqual(requests.filter(([url]) => url === '/abbrev'), [
      ['/abbrev', 'application/json', false],
      ['/abbrev', 'application/json', false],
    ])
    const hash = createHash('sha256').update('make-fetch-happen:request-cache:' + registry + 'abbrev').digest('hex')
    const bucket = join(seed.cache, '_cacache/index-v5', hash.slice(0, 2), hash.slice(2, 4), hash.slice(4))
    const original = readFileSync(bucket)
    const record = JSON.parse(original.toString().split('\t')[1])
    assert.deepEqual(record.metadata.reqHeaders, { accept: 'application/json' })
    assert.deepEqual(record.metadata.resHeaders, { 'content-type': 'application/json', 'cache-control': 'public, max-age=60' })
    const before = requests.length
    const replay = await install('replay', false, seed.cache)
    assert.deepEqual(replay.files, reference.files)
    compareInstalled('Public metadata replay', replay.tree, reference.tree)
    assert.deepEqual(readFileSync(bucket), original)
    assert.equal(requests.length, before)
    console.log('npm installed offline without a lock from public mod metadata and tarball bytes')
  } finally {
    server.close()
    rmSync(dir, { recursive: true, force: true })
  }
}

async function localTarballCache () {
  const fromNpm = require('node:module').createRequire(npm)
  const cacache = fromNpm('cacache')
  const tar = fromNpm('tar')
  const file = 'abbrev-1.1.1.tgz'
  const archive = readFileSync(join(__dirname, '../crates/pacote/tests/fixtures', file))
  const integrity = 'sha512-' + createHash('sha512').update(archive).digest('base64')
  const key = 'pacote:tarball:file:' + file
  const dir = mkdtempSync(join(tmpdir(), 'modpkg-local-cache-'))
  const readback = async native => {
    const home = join(dir, native ? 'mod' : 'npm')
    const cwd = join(home, 'app')
    const cache = join(home, 'cache')
    const output = join(home, 'unpacked')
    mkdirSync(cwd, { recursive: true })
    mkdirSync(output)
    const env = {
      PATH: process.env.PATH, HOME: home, USERPROFILE: home,
      npm_config_cache: cache, npm_config_offline: 'true', npm_config_ignore_scripts: 'true',
      npm_config_userconfig: join(home, 'user.npmrc'), npm_config_globalconfig: join(home, 'global.npmrc'),
      npm_config_update_notifier: 'false',
    }
    const cli = (useMod, ...args) => execFileSync(useMod ? mod : process.execPath,
      useMod ? ['cache', ...args] : [npm, 'cache', ...args],
      { cwd, env, encoding: 'utf8', timeout: 30000 })
    const source = join(cwd, file)
    writeFileSync(source, archive)
    cli(native, 'add', './' + file)
    rmSync(source)

    // Both CLIs must enumerate the entire cache without access to the input.
    const listing = cli(false, 'ls')
    assert.equal(listing, key + '\n')
    assert.equal(cli(true, 'ls'), listing)
    const store = join(cache, '_cacache')
    const entry = await cacache.get(store, key)
    assert.equal(entry.integrity, integrity)
    assert.equal(entry.size, archive.length)
    assert.deepEqual(entry.data, archive)
    assert.deepEqual(await cacache.get.byDigest(store, integrity), archive)
    await new Promise((resolve, reject) => {
      const unpack = tar.x({ cwd: output, strip: 1 })
      unpack.once('error', reject)
      unpack.once('close', resolve)
      unpack.end(entry.data)
    })
    assert.equal(JSON.parse(readFileSync(join(output, 'package.json'), 'utf8')).version, '1.1.1')
    assert(existsSync(join(output, 'abbrev.js')))
    return treeEntries(output, '.')
  }
  try {
    const reference = await readback(false)
    compareInstalled('Offline local tarball cache', await readback(true), reference)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

localTarballCache().then(publicPackumentReplay).catch(error => {
  console.error(error)
  process.exitCode = 1
})
