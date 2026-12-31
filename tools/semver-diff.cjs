// Opt-in, offline differential test. See semver-diff.md.
'use strict'
const assert = require('node:assert/strict')
const { execFileSync } = require('node:child_process')
const { mkdirSync, mkdtempSync, readFileSync, rmSync } = require('node:fs')
const { tmpdir } = require('node:os')
const { join, resolve } = require('node:path')

function subsetCases (semver, rows) {
  const values = [
    '*', '1', '2', '~1', '^1.2.3', '^1.2.3-pre', '^0.2.1-pre.0', '1 || 2',
    '1 || >2 <1', '', '2 <1', '1.2.3 1.2.4', '1.x', '>0', '<=1.0.1',
  ]
  const versions = [
    '0.0.0', '0.0.0-0', '1.2.3-pre.0', '1.2.3-0', '1.2.3', '2.0.0', '1', '0.1', '1.2.x',
  ]
  for (const op of ['=', '<', '>', '>=', '<=']) {
    for (const v of versions) {
      values.push(op + v)
    }
  }
  for (const mode of [0, 2]) {
    const options = { includePrerelease: mode === 2 }
    for (const a of values) {
      for (const b of values) {
        const pairs = [[a, b], [a + ' ' + b, a], [a, a + ' ' + b], [a + ' || ' + b, '>=0.0.0']]
        for (const [sub, dom] of pairs) {
          let result
          try {
            result = semver.subset(sub, dom, options)
          } catch (error) {
            if (!(error instanceof TypeError)) throw error
            result = 'invalid'
          }
          rows.push(['subset', mode, sub, dom, result].join('\t'))
        }
      }
    }
  }
}

// Extend test/functions/coerce.js with padded tokens in both suffixes.
function coerceCases (semver, rows) {
  for (const mode of [0, 1, 2, 3]) {
    const options = { loose: Boolean(mode & 1), includePrerelease: Boolean(mode & 2) }
    const check = (input, rtl) => {
      const value = semver.coerce(input, { ...options, rtl })
      const result = value ? value.version + '+' + value.build.join('.') : 'invalid'
      rows.push(['coerce', mode, input, rtl ? 'rtl' : 'ltr', result].join('\t'))
    }
    for (const core of ['1', '1.2', '1.2.3', 'version 1.2.3']) {
      for (const pre of ['', '-0', '-01', '-01alpha', '-rc.0', '-rc.01', '-rc.01alpha', '-rc.5']) {
        for (const build of ['', '+0', '+01', '+linux.001']) {
          check(core + pre + build, false)
        }
      }
    }
    for (const core of ['1', '1.2', '1.2.3', '1.2.3.4']) {
      for (const suffix of ['-rc.5', '-alpha.4.beta', '+build.4.foo.5.b', '-rc.1+linux.3']) {
        for (const tail of ['', '!', '!!', '\u672b', '\u{1f980}']) {
          check(core + suffix + tail, true)
        }
      }
    }
  }
}

// A minimum is a strict object even when its comparators were parsed loosely.
// Keep exceptions distinct from unsatisfiable ranges and check both option flags.
function minVersionCases (semver, rows) {
  const bounds = [
    '0.0.0-0', '01.02.03', '1.2.3', '1.2.3-alpha.1+09', '1.2.3-01',
    '2.0.0-09007199254740992', '1.2.9007199254740991', '1.x',
  ]
  for (let mode = 0; mode < 4; mode++) {
    const opts = { loose: !!(mode & 1), includePrerelease: !!(mode & 2) }
    for (const bound of bounds) {
      for (const op of ['', '<', '<=', '>', '>=', '~']) {
        const cmp = op + bound
        for (const input of [cmp, '>=1 ' + cmp, cmp + ' <3', '1 || ' + cmp, '* || ' + cmp]) {
          let result
          try {
            const v = semver.minVersion(input, opts)
            result = v ? [v.version, v.build.join('.'), +v.loose, +v.includePrerelease].join('|') : 'none'
          } catch (error) {
            if (!(error instanceof TypeError)) throw error
            result = 'invalid'
          }
          rows.push(['minVersion', mode, input, '', result].join('\t'))
        }
      }
    }
  }
}

function rangeCases (semver, rows) {
  const digits = ['0', '1', 'x', '*']
  const patches = ['0', '1', 'x', 'X', '*', '01', 'v1', '']
  const suffixes = ['', '-beta', '-', '-0', '-bad/', '+build']
  const prefixes = [
    '=', 'v', 'vv', '==', '~', '~>', '~ >', '^', '~v', '^v', '>', '>=', '<', '<=', '^=', '~=',
    '===', '>==', 'v=',
  ]
  const values = [
    'x', '1', '1.2', '01.02', '1.x', '1.2.3', '1.2.3-beta', '1.2.3+build', '1.2.3-0',
    '1.2.3-01', '1.2.x', '1.2.x-beta', '1.2.x+build', '1.x.2', '1.0.0a', '0.0.0',
    '0.0.0-0', '*', 'v1', 'v1.2.3', 'broken', '',
  ]
  for (let mode = 0; mode < 4; mode++) {
    const opts = { loose: !!(mode & 1), includePrerelease: !!(mode & 2) }
    const check = raw => rows.push([
      'validRange', mode, raw, '', semver.validRange(raw, opts) ?? 'invalid',
    ].join('\t'))
    for (const op of ['', '<', '>', '<=', '>=', '^', '~', '~>', '=']) {
      for (const major of digits) {
        for (const minor of digits) {
          for (const patch of patches) {
            const base = op + [major, minor, patch].join('.')
            for (const suffix of suffixes) check(base + suffix)
          }
        }
      }
    }
    for (const left of values) {
      for (const op of prefixes) {
        check(op + left)
        check(op + ' ' + left)
      }
      for (const right of values) {
        for (const mid of [' - ', ' || ', ' ', ' >=', ' ^', ' ~', ' <']) check(left + mid + right)
      }
    }
  }
}

function run (checkout, tmp) {
  const crate = resolve(__dirname, '../crates/node-semver')
  const manifest = readFileSync(join(crate, 'Cargo.toml'), 'utf8')
  const pin = manifest.match(/^revision = "([a-f0-9]{40})"$/m)?.[1]
  assert.ok(pin, 'Missing pinned node-semver revision')
  const git = (...args) => execFileSync('git', ['--no-replace-objects', '-C', checkout, ...args])
  if (git('rev-parse', 'HEAD').toString().trim() !== pin) {
    throw new Error('Expected npm/node-semver checkout at ' + pin)
  }
  // Read the pinned tree so worktree edits and ignored dependencies cannot affect the oracle.
  const oracle = join(tmp, 'oracle')
  mkdirSync(oracle)
  execFileSync('tar', ['-xf', '-', '-C', oracle], { input: git('archive', pin) })
  const semver = require(join(oracle, 'index.js'))
  // test/index.js also inspects JS-only descriptor flags on the pinned export.
  const prop = Object.getOwnPropertyDescriptor(semver, 'SEMVER_SPEC_VERSION')
  assert.equal(prop.get, undefined)
  assert.equal(prop.set, undefined)
  assert.equal(prop.configurable, true)
  assert.equal(prop.enumerable, true)
  assert.equal(prop.value, require(join(oracle, 'internal/constants.js')).SEMVER_SPEC_VERSION)
  assert.equal(prop.value, '2.0.0')
  const rows = []
  subsetCases(semver, rows)
  assert.equal(rows.length, 28800)
  rangeCases(semver, rows)
  assert.equal(rows.length, 73344)
  coerceCases(semver, rows)
  assert.equal(rows.length, 74176)
  minVersionCases(semver, rows)
  assert.equal(rows.length, 75136)

  // This crate has no dependencies. Keep every build artifact outside the workspace.
  const lib = join(tmp, 'libmodpkg_node_semver.rlib')
  const binary = join(tmp, process.platform === 'win32' ? 'compare.exe' : 'compare')
  const compile = (...args) => execFileSync('rustc', ['--edition=2024', ...args], { stdio: 'inherit' })
  compile('--crate-name', 'modpkg_node_semver', '--crate-type', 'lib', join(crate, 'src/lib.rs'), '-o', lib)
  compile('--extern', 'modpkg_node_semver=' + lib, join(__dirname, 'semver-diff.rs'), '-o', binary)
  console.log('Comparing against npm/node-semver ' + pin)
  execFileSync(binary, [], { input: rows.join('\n') + '\n', stdio: ['pipe', 'inherit', 'inherit'] })
}

if (process.argv.length !== 3) {
  console.error('Usage: node tools/semver-diff.cjs <node-semver-checkout>')
  process.exitCode = 2
} else {
  const tmp = mkdtempSync(join(tmpdir(), 'modpkg-semver-'))
  try {
    run(resolve(process.argv[2]), tmp)
  } catch (error) {
    console.error(error.message)
    process.exitCode = 1
  } finally {
    rmSync(tmp, { recursive: true, force: true })
  }
}
