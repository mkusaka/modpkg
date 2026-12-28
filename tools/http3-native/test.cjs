'use strict'

const assert = require('node:assert/strict')
const test = require('node:test')
const { metadata } = require('../http3-bench.cjs')
const { check, fixture } = require('./run.cjs')

test('only the dedicated loopback listener offers HTTP/3', () => {
  const config = fixture(1111, 2222)
  assert.equal(config.admin.disabled, true)
  const { registry, tcp } = config.apps.http.servers
  assert.deepEqual(registry.listen, ['127.0.0.1:1111'])
  assert.deepEqual(tcp.listen, ['127.0.0.1:2222'])
  assert.ok(registry.protocols.includes('h3'))
  assert.ok(!tcp.protocols.includes('h3'))
  for (const server of [registry, tcp]) {
    assert.deepEqual(server.routes[0].match, [{ method: ['GET'], path: ['/fixture'] }])
    assert.equal(server.automatic_https.disable, true)
  }
})

function inputs () {
  const samples = ['fresh', 'pooled', 'tcp-only'].flatMap(mode =>
    [false, true].map(candidate => ({ mode, candidate, total_ms: 1, trial: 0 })))
  const logs = [false, true, false, true, false, true, false, false].map((h3, i) => ({
    status: 200,
    size: Buffer.byteLength(metadata()),
    request: {
      remote_ip: '127.0.0.1', remote_port: String(i === 4 || i === 5 ? i - 3 : i + 1),
      method: 'GET', uri: '/fixture', headers: {}, proto: h3 ? 'HTTP/3.0' : 'HTTP/1.1',
    },
  }))
  return [samples, logs, 1]
}

test('rejects wrong protocols, pooled reconnects, credentials and unintended requests', () => {
  assert.equal(Object.keys(check(...inputs())).length, 6)
  for (const change of [
    ([, logs]) => { logs[3].request.proto = 'HTTP/1.1' },
    ([, logs]) => { logs[4].request.remote_port = '99' },
    ([, logs]) => { logs[2].request.headers.Authorization = ['REDACTED'] },
    ([, logs]) => { logs[1].request.method = 'PUT' },
    ([, logs]) => { logs[2].size-- },
    ([, logs]) => logs.pop(),
    ([samples]) => { samples[3].total_ms = NaN },
    ([samples]) => { samples[2].trial = 1 },
    ([, logs]) => { logs[2].request.remote_port = '1' },
  ]) {
    const args = inputs()
    change(args)
    assert.throws(() => check(...args))
  }
})
