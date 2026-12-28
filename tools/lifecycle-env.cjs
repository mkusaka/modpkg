'use strict'
// Compare the pinned npm implementation with a native, non-spawning probe.
const assert = require('node:assert/strict')
const { execFileSync } = require('node:child_process')
const { createRequire } = require('node:module')
const path = require('node:path')

const [binary, oracle, mode] = process.argv.slice(2)
assert(mode === undefined || mode === '--full')
const npm = createRequire(path.resolve(oracle))
assert.equal(npm('../package.json').version, '12.2.3')
const packageEnvs = npm('@npmcli/run-script/lib/package-envs.js')
const setPath = npm('@npmcli/run-script/lib/set-path.js')
const shim = path.join(path.dirname(npm.resolve('@npmcli/run-script/lib/set-path.js')), 'node-gyp-bin')

// Keep decimal spellings until each implementation parses its own input.
const numbers = [
  '1.0', '-0.0', '1e-6', '1e-7', '-1e-7', '1e21', '1e20', '-1e21', '1e-324',
  '5e-324', '18446744073709551615', '9007199254740993', '0.123456789012345678',
  '3.141592653589793', '2.2250738585072014e-308',
]
const paths = []
if (mode === '--full') {
  let seed = 913441
  const next = () => {
    seed ^= seed << 13
    seed ^= seed >>> 17
    seed ^= seed << 5
    return seed >>> 0
  }
  for (let i = 0; i < 10000; i++) numbers.push(String(next() * 8192 + next() % 1000 + 0.25))
  const bytes = Buffer.alloc(8)
  for (let i = 0; i < 30000; i++) {
    bytes.writeUInt32LE(next())
    bytes.writeUInt32LE(next(), 4)
    const number = bytes.readDoubleLE()
    if (Number.isFinite(number)) numbers.push(String(number))
  }
  const parts = [
    '', 'a', 'b', 'a/', './a', '"quoted"', 'a:b', '::', 'c:c', 'x:y:', 'x',
    'x:y:x', ':a:', ':', 'a/../b', 'two words', '東京', 'δ',
  ]
  for (const first of parts) {
    paths.push({ PATH: first })
    for (const second of parts) {
      paths.push({ PATH: first, Path: second })
      for (const third of parts.slice(0, 4)) {
        paths.push({ PATH: first, Path: second, path: third })
      }
    }
  }
  assert.equal(numbers.length, 40001)
  assert.equal(paths.length, 1638)
} else {
  numbers.push('-91179136796924.62', '1353719557120253.2', '2.6453208367454332e-90')
  paths.push(
    { PATH: '' },
    { PATH: '', Path: '' },
    { PATH: '', Path: '', path: '' },
    { PATH: 'a:a', Path: 'a/:a:./a' },
    { PATH: ':"a b"::a', Path: ':a:a b:a b:b', path: 'a b:b:c' },
    { PATH: '東京:δ', Path: 'δ:東京:東京/' },
  )
}

const input = `{"config":[${numbers.join(',')}],"paths":${JSON.stringify(paths)}}`
const [env, actual] = JSON.parse(execFileSync(binary, [], {
  input, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, timeout: 60000,
}))
const expected = packageEnvs(JSON.parse(input))
assert.equal(Object.keys(env).length, numbers.length)
for (const [i, number] of numbers.entries()) {
  const name = `npm_package_config_${i}`
  assert.equal(env[name], expected[name], `numeric input ${number}`)
}
assert.equal(actual.length, paths.length)
for (const [i, fields] of paths.entries()) {
  const reference = setPath(process.cwd(), [], { ...fields })
  for (const name of Object.keys(reference)) {
    // make_spawn_args has no runtime node-gyp shim. Drop just that entry.
    const entries = reference[name].split(path.delimiter)
    const at = entries.indexOf(shim)
    assert.notEqual(at, -1)
    entries.splice(at, 1)
    reference[name] = entries.join(path.delimiter)
  }
  assert.deepEqual(actual[i], reference, JSON.stringify(fields))
}
console.log(`Matched ${numbers.length} lifecycle numbers and ${paths.length} PATH combinations.`)
