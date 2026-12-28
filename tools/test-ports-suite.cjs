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
})`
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
