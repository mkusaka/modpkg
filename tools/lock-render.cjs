'use strict'
// Compare native lock serialization to the formatter bundled with npm.
// Read tracked data files only. Never execute code from the checkout.
const assert = require('node:assert/strict')
const { execFileSync } = require('node:child_process')
const { readFileSync } = require('node:fs')
const { createRequire } = require('node:module')
const path = require('node:path')

const [binary, oracle, checkout] = process.argv.slice(2)
const npm = createRequire(path.resolve(oracle))
const stringify = npm('json-stringify-nice')
const { keyOrder } = npm('@npmcli/arborist').Shrinkwrap
const files = execFileSync('git', [
  '-C', checkout, 'ls-files', '-z', '--', 'package-lock.json', '*/package-lock.json',
], { encoding: 'utf8' }).split('\0').filter(Boolean)
const invalid = []

function compare (name, input) {
  const output = execFileSync(binary, [], {
    input, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, timeout: 30000,
  })
  const actual = JSON.parse(output)
  let data
  try {
    data = JSON.parse(input.toString().replace(/^\uFEFF/, ''))
  } catch (err) {
    if (!(err instanceof SyntaxError)) throw err
    assert.equal(actual, null, name)
    invalid.push(name)
    return
  }
  const normal = stringify(data, keyOrder, 2)
  const expected = [
    normal,
    stringify(data, keyOrder, '\t').replaceAll('\n', '\r\n'),
    '\uFEFF' + normal.replaceAll('\n', '\r\n'),
  ]
  assert.equal(actual?.length, expected.length, name)
  for (const [i, text] of expected.entries()) {
    if (actual[i] !== text) {
      const bytes = Buffer.from(text)
      const found = Buffer.from(actual[i])
      let offset = 0
      while (offset < bytes.length && bytes[offset] === found[offset]) offset++
      assert.fail(`${name} format ${i} differs at byte ${offset}`)
    }
  }
}

assert.equal(files.length, 96)
for (const file of files) compare(file, readFileSync(path.join(checkout, file)))
assert.deepEqual(invalid, [
  'workspaces/arborist/test/fixtures/conflict-package-lock/package-lock.json',
  'workspaces/arborist/test/fixtures/workspace3/packages/a/package-lock.json',
])
compare('array-index order', '{"name":"pkg","10":false,"2":{},"1":"a","01":"b","4294967295":"z","4294967294":"x","-1":"y"}')
compare('Unicode collation', '{"z":{},"é":1,"e\\u0301":0,"A":{},"a":1}')
console.log(`Matched ${files.length - invalid.length} npm locks and two synthetic locks in three formats. Both parsers rejected ${invalid.length} malformed inputs.`)
