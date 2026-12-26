// Real registry smoke test using the pinned npm oracle. All writes are temporary.
'use strict'
const { mkdtempSync, mkdirSync, rmSync, readFileSync, writeFileSync, existsSync } = require('node:fs')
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
  run(mod, 'install', '--ignore-scripts', '--offline')
  assert.deepEqual(snapshot(), before)
  run(mod, 'ci', '--ignore-scripts', '--offline', '--omit=dev')
  assert(!existsSync(join(cwd, 'node_modules/typescript')))
  run(mod, 'test')
  run(mod, 'ci', '--ignore-scripts', '--offline')
  run(mod, 'test')
  run(mod, 'run', 'build')
  run(process.execPath, 'index.js')
  assert.deepEqual(snapshot(), before)
  run(mod, 'install', 'is-number@7.0.0', '--ignore-scripts')
  const after = snapshot()
  oracle('ci', '--ignore-scripts', '--offline')
  assert.deepEqual(snapshot(), after)
  oracle('test')

  // Exercise empty peer maps, optional native dependencies and nested bins.
  write('package.json', JSON.stringify({name: 'server', version: '1.0.0',
    dependencies: {express: '5.1.0'}, devDependencies: {vite: '6.3.5'}}))
  write('index.html', '<script type="module" src="/entry.js"></script>')
  write('entry.js', 'document.title = "fixture"')
  oracle('install', '--ignore-scripts')
  const server = snapshot()
  run(mod, 'ci', '--offline', '--ignore-scripts')
  run(process.execPath, '-e', 'require("express")()')
  run(mod, 'install', '--offline', '--ignore-scripts')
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
} finally {
  rmSync(base, { recursive: true, force: true })
}
