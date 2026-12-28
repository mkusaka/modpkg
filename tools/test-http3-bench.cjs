'use strict'

const assert = require('node:assert/strict')
const test = require('node:test')
const { protocols, metadata, request, serverConfig, validate, median } = require('./http3-bench.cjs')

test('skip unsupported HTTP/3 and choose an available control', () => {
  const help = ' --http3-only '
  assert.equal(protocols('Features: HTTP2', help), null)
  assert.equal(protocols('Features: HTTP3', '--http3'), null)
  assert.deepEqual(protocols('Features: HTTP3', help), ['1.1', '3'])
  assert.deepEqual(protocols('Features: HTTP3 HTTP2', help), ['2', '3'])
})

test('both protocols use one local route with a no-store request and response', () => {
  const config = serverConfig(8081)
  const server = config.apps.http.servers.registry
  assert.ok(config.admin.disabled && server.automatic_https.disable)
  assert.deepEqual(server.listen, ['127.0.0.1:8081'])
  assert.deepEqual(server.protocols, ['h1', 'h2', 'h3'])
  const route = server.routes[0]
  assert.deepEqual(route.match[0].header['Cache-Control'], ['no-store'])
  assert.deepEqual(route.handle[0].response.set['Cache-Control'], ['no-store'])
  for (const [protocol, flag] of [['1.1', '--http1.1'], ['2', '--http2'], ['3', '--http3-only']]) {
    const args = request(8081, protocol)
    assert.equal(args[0], '-q')
    assert.equal(args.at(-1), 'https://localhost:8081/fixture')
    assert.equal(args[args.indexOf('--resolve') + 1], 'localhost:8081:127.0.0.1')
    assert.equal(args[args.indexOf('--noproxy') + 1], '*')
    assert.ok(args.includes(flag) && args.includes('Cache-Control: no-store'))
    assert.ok(args.includes('--cacert') && !args.includes('--insecure'))
  }
})

const body = Buffer.from(metadata())
function report (stats = {}, headers = {}) {
  return JSON.stringify({
    http_version: '3', remote_ip: '127.0.0.1', http_code: 200, ssl_verify_result: 0,
    num_connects: 1, num_redirects: 0, size_download: body.length,
    time_appconnect: 0.002, time_starttransfer: 0.003, time_total: 0.004,
    ...stats,
  }) + '\n' + JSON.stringify({
    'cache-control': ['no-store'], 'content-type': ['application/json'], ...headers,
  }, null, 2)
}

test('measure deterministic identical registry responses', () => {
  const pkg = JSON.parse(body)
  assert.equal(Object.keys(pkg.versions).length, 256)
  assert.equal(pkg.versions[pkg['dist-tags'].latest].name, pkg.name)
  for (const protocol of ['1.1', '2', '3']) {
    const result = validate(protocol, report({ http_version: protocol }), Buffer.from(metadata()), body)
    assert.deepEqual(result, { protocol, handshake_ms: 2, first_byte_ms: 3, total_ms: 4 })
  }
  assert.equal(median([0, 30, 10, 4]), 7)
  assert.equal(median([15, 1, 3]), 3)
})

test('reject fallback, reused connections, redirects, status errors and timing gaps', () => {
  for (const change of [
    { http_version: '2' }, { remote_ip: '::1' }, { num_connects: 0 }, { num_redirects: 1 },
    { http_code: 404 }, { ssl_verify_result: 1 }, { time_total: null }, { size_download: 0 },
  ]) assert.throws(() => validate('3', report(change), body, body))
})

test('reject cacheable, encoded, cached, truncated and corrupt responses', () => {
  for (const change of [
    { 'cache-control': ['public'] }, { 'cache-control': undefined },
    { 'content-encoding': ['gzip'] }, { age: ['1'] },
  ]) assert.throws(() => validate('3', report({}, change), body, body))
  const corrupt = Buffer.from(body)
  corrupt[15] ^= 1
  for (const data of [corrupt, body.subarray(1)]) {
    assert.throws(() => validate('3', report(), data, body), /payload mismatch/)
  }
})

test('fallback uses authenticated HTTPS on the TCP-only listener', () => {
  const { registry, tcp } = serverConfig(8081, 8082).apps.http.servers
  assert.deepEqual(registry.protocols, ['h1', 'h2', 'h3'])
  assert.deepEqual(tcp.listen, ['127.0.0.1:8082'])
  assert.deepEqual(tcp.protocols, ['h1', 'h2'])
  assert.deepEqual(tcp.routes, registry.routes)
  assert.deepEqual(tcp.tls_connection_policies, registry.tls_connection_policies)
  const args = request(8082, 'fallback')
  assert.equal(args.at(-1), 'https://localhost:8082/fixture')
  assert.ok(args.includes('--http3') && !args.includes('--http3-only'))
  assert.ok(args.includes('--cacert') && !args.includes('--insecure'))
  assert.equal(validate('2', report({ http_version: '2' }), body, body).protocol, '2')
  assert.throws(() => validate('2', report(), body, body))
  assert.throws(() => validate('2', report({ http_version: '2', ssl_verify_result: 1 }), body, body))
})
