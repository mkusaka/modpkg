// Exercise the declaration parser without loading upstream modules.
const assert = require('node:assert/strict')
const { execFileSync } = require('node:child_process')
const path = require('node:path')
const source = `throw Error('fixture must never run')
t.test('outer', t => {
  t.plan(3)
  t.equal(1, 1)
  t.test('inner', t => {
    t.test('leaf', t => t.same([], []))
    t.matchSnapshot('inner')
  })
  t.test('sibling', t => t.pass())
  t.end()
})
tap.test('container', t => {
  t.before(() => t.fixture('dir', {}))
  t.test('leaf', t => t.ok(true))
})
t.equal(2, 2)
t.mock('fixture')
const helper = t => t.same([], [])
for (const item of items) tap.ok(item)
require('tap').throws(f)
function check (tap) { tap.notOk(false) }
const fn = function () { t.match({}, {}) }
other.equal(1, 1)`
const [file] = JSON.parse(execFileSync(process.execPath, [
  '--expose-internals', path.join(__dirname, 'test-ports.cjs'),
], { input: JSON.stringify([{ file: 'nested.js', source }]), encoding: 'utf8' }))
assert.deepEqual(file.records.map(r => r.name),
  ['outer', 'inner', 'leaf', 'sibling', 'container', 'leaf'])
assert.deepEqual(file.records.map(r => r.suite), [true, true, false, false, true, false])
assert.deepEqual(file.records.map(r => r.calls), [
  [{ line: 4, column: 3, method: 'equal' }],
  [{ line: 7, column: 5, method: 'matchSnapshot' }],
  undefined, undefined, undefined, undefined,
])
assert.deepEqual(file.outside_calls, [
  { line: 16, column: 1, method: 'equal', scope: 'module', repeated: false },
  { line: 18, column: 21, method: 'same', scope: 'helper', repeated: false },
  { line: 19, column: 27, method: 'ok', scope: 'module', repeated: true },
  { line: 20, column: 1, method: 'throws', scope: 'module', repeated: false },
  { line: 21, column: 24, method: 'notOk', scope: 'helper', repeated: false },
  { line: 22, column: 26, method: 'match', scope: 'helper', repeated: false },
])
