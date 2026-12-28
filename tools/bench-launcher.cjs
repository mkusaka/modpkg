'use strict'
// Linux release probe. A fresh preloaded Node process observes the actual
// installed launcher and writes only durations and field-presence booleans.
const assert = require('node:assert/strict')
const child = require('node:child_process')
const fs = require('node:fs')
const path = require('node:path')
const clock = process.hrtime.bigint

function observe () {
  const stats = {}
  const report = process.report
  const getReport = report.getReport
  report.getReport = function (...args) {
    assert.equal(stats.report_ns, undefined)
    const start = clock()
    const value = getReport.apply(this, args)
    stats.report_ns = Number(clock() - start)
    stats.has_env = Object.hasOwn(value, 'environmentVariables')
    stats.has_network = Object.hasOwn(value.header, 'networkInterfaces')
    return value
  }
  const spawnSync = child.spawnSync
  child.spawnSync = function (binary, args, options) {
    assert.equal(stats.native_ns, undefined)
    assert.equal(fs.realpathSync(binary), process.env.BENCH_EXPECTED_NATIVE)
    assert.deepEqual(args, ['--version'])
    const start = clock()
    const result = spawnSync.call(this, binary, args, options)
    stats.native_ns = Number(clock() - start)
    return result
  }
  process.once('exit', () => fs.writeSync(3, JSON.stringify(stats)))
}

function sample (env, shim, reference, reduced) {
  const flags = reduced ? ['--report-exclude-network', '--report-exclude-env'] : []
  const command = [...flags, '--require', __filename, shim, '--version']
  const start = clock()
  const result = child.spawnSync(process.execPath, command, {
    env, timeout: 30000, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe', 'pipe'],
  })
  const elapsed = Number(clock() - start)
  if (result.error) throw result.error
  assert.equal(result.status, 0, result.stderr)
  assert.equal(result.stderr, '')
  assert.equal(result.stdout, reference)
  const stats = JSON.parse(result.output[3])
  assert.equal(stats.has_env, !reduced)
  assert.equal(stats.has_network, !reduced)
  assert.ok(stats.native_ns > 0 && stats.report_ns > 0)
  assert.ok(stats.native_ns + stats.report_ns < elapsed)
  return { elapsed_ns: elapsed, report_ns: stats.report_ns, native_ns: stats.native_ns }
}

function main () {
  const native = fs.realpathSync(process.argv[2])
  const shim = path.resolve(process.argv[3])
  const env = {
    PATH: process.env.PATH,
    HOME: process.cwd(),
    BENCH_EXPECTED_NATIVE: native,
    npm_config_offline: 'true',
    npm_config_update_notifier: 'false',
  }
  const reference = child.execFileSync(native, ['--version'], { env, encoding: 'utf8', timeout: 30000 })
  assert.match(reference, /^\d+\.\d+\.\d+(?:[-+]\S+)?\s*$/)
  for (const extra of [0, 128]) {
    for (let i = 0; i < extra; i++) env['BENCH_DATA_' + i] = 'x'.repeat(128)
    const samples = []
    for (let i = -2; i < 31; i++) {
      const pair = {}
      for (const reduced of i % 2 ? [true, false] : [false, true]) {
        pair[reduced ? 'reduced' : 'normal'] = sample(env, shim, reference, reduced)
      }
      if (i >= 0) samples.push(pair)
    }
    console.log(JSON.stringify({ probe: 'launcher-report', added_variables: extra, samples }))
  }
}

if (require.main === module) main()
else observe()
