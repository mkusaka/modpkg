#!/usr/bin/env node
// PERF-020. Transport probe only. Nothing is installed or downloaded.
'use strict'

const assert = require('node:assert/strict')
const { spawn, spawnSync } = require('node:child_process')
const { createHash } = require('node:crypto')
const fs = require('node:fs')
const dgram = require('node:dgram')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')
const { once } = require('node:events')
const { setTimeout: sleep } = require('node:timers/promises')

const host = '127.0.0.1'
const name = 'fixture'
const flags = { '1.1': '--http1.1', '2': '--http2', '3': '--http3-only', fallback: '--http3' }

function protocols (version, help) {
  const features = new Set((version.match(/^Features: (.*)$/m)?.[1] || '').split(/\s+/))
  if (!features.has('HTTP3') || !help.includes('--http3-only')) return null
  return [features.has('HTTP2') ? '2' : '1.1', '3']
}

function metadata () {
  const versions = {}
  for (let i = 0; i < 256; ++i) {
    const version = '1.0.' + i
    versions[version] = {
      name, version, dependencies: { other: '^2.0.0' },
      dist: { tarball: 'https://localhost/fixture/-/fixture-' + version + '.tgz' },
    }
  }
  return JSON.stringify({ name, 'dist-tags': { latest: '1.0.255' }, versions })
}

function serverConfig (port, tcpPort) {
  const config = {
    admin: { disabled: true },
    apps: {
      tls: { certificates: { load_files: [{ certificate: 'cert.pem', key: 'key.pem' }] } },
      http: {
        servers: {
          registry: {
            listen: [host + ':' + port],
            protocols: ['h1', 'h2', 'h3'],
            automatic_https: { disable: true },
            tls_connection_policies: [{}],
            routes: [{
              match: [{ path: ['/' + name], header: { 'Cache-Control': ['no-store'] } }],
              handle: [
                { handler: 'headers', response: { set: {
                  'Cache-Control': ['no-store'], 'Content-Type': ['application/json'],
                } } },
                { handler: 'file_server', root: 'public' },
              ],
            }],
          },
        },
      },
    },
  }
  if (tcpPort !== undefined) {
    const servers = config.apps.http.servers
    servers.tcp = { ...servers.registry, listen: [host + ':' + tcpPort], protocols: ['h1', 'h2'] }
  }
  return config
}

function request (port, protocol) {
  return ['-q', '--ipv4', '--silent', '--show-error', '--noproxy', '*', '--proto', '=https',
    '--resolve', 'localhost:' + port + ':' + host, '--cacert', 'cert.pem',
    '--max-time', '5', '-H', 'Cache-Control: no-store', flags[protocol],
    '--output', 'response', '--write-out', '%{json}\n%{header_json}',
    'https://localhost:' + port + '/' + name]
}

function validate (protocol, text, body, expected) {
  const split = text.indexOf('\n')
  const stats = JSON.parse(text.slice(0, split))
  const headers = JSON.parse(text.slice(split + 1))
  assert.equal(stats.http_version, protocol, 'unexpected HTTP fallback')
  assert.equal(stats.remote_ip, host)
  assert.equal(stats.http_code, 200)
  assert.equal(stats.ssl_verify_result, 0)
  assert.equal(stats.num_connects, 1)
  assert.equal(stats.num_redirects, 0)
  assert.deepEqual(headers['cache-control'], ['no-store'])
  assert.deepEqual(headers['content-type'], ['application/json'])
  assert.equal(headers['content-encoding'], undefined)
  assert.equal(headers.age, undefined)
  assert.equal(stats.size_download, expected.length)
  assert.ok(body.equals(expected), 'registry payload mismatch')
  const { time_appconnect: tls, time_starttransfer: first, time_total: total } = stats
  assert.ok([tls, first, total].every(n => Number.isFinite(n) && n >= 0))
  return { protocol, handshake_ms: tls * 1000, first_byte_ms: first * 1000, total_ms: total * 1000 }
}

function median (values) {
  const sorted = [...values].sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  return (sorted[mid] + sorted[sorted.length - 1 - mid]) / 2
}

async function localPort () {
  const listener = net.createServer()
  listener.listen(0, host)
  await once(listener, 'listening')
  const { port } = listener.address()
  await new Promise(resolve => listener.close(resolve))
  return port
}

function runner (cwd) {
  const env = { PATH: process.env.PATH, LC_ALL: 'C' }
  if (cwd) Object.assign(env, { HOME: cwd, TMPDIR: cwd })
  if (process.env.SystemRoot) env.SystemRoot = process.env.SystemRoot
  const options = { cwd, env, encoding: 'utf8', timeout: 10000 }
  const command = (file, args) => {
    const result = spawnSync(file, args, options)
    if (result.error) throw result.error
    if (result.status !== 0) throw new Error(file + ' failed: ' + result.stderr)
    return result.stdout
  }
  return { env, command }
}

function capabilities () {
  const { command } = runner()
  const version = command('curl', ['-q', '--version'])
  const pair = protocols(version, command('curl', ['-q', '--help', 'all']))
  if (!pair) return { status: 'skipped', reason: 'curl lacks HTTP3 or --http3-only' }
  const caddy = command('caddy', ['version']).trim()
  const openssl = command('openssl', ['version']).trim()
  return { version, pair, caddy, openssl }
}

// Drop UDP datagrams while serving verified HTTPS on the matching TCP
// port. A fresh socket per transfer excludes queued probes from prior runs.
async function withProbe (port, transfer) {
  const sink = dgram.createSocket('udp4')
  sink.bind(port, host)
  await once(sink, 'listening')
  try {
    const row = transfer()
    // curl runs synchronously. Node receives the queued datagram when
    // control returns to the event loop.
    const [, peer] = await once(sink, 'message', { signal: AbortSignal.timeout(2000) })
    assert.equal(peer.address, host)
    return row
  } finally {
    sink.close()
    await once(sink, 'close')
  }
}

async function benchmark (cwd, runs, { version, pair, caddy, openssl }) {
  const { env, command } = runner(cwd)
  const tcpPort = await localPort()
  let port = await localPort()
  while (port === tcpPort) port = await localPort()
  const write = (file, data) => fs.writeFileSync(path.join(cwd, file), data)
  const payload = Buffer.from(metadata())
  fs.mkdirSync(path.join(cwd, 'public'))
  write('public/' + name, payload)
  write('server.json', JSON.stringify(serverConfig(port, tcpPort)))
  command('openssl', ['req', '-newkey', 'rsa:2048', '-x509', '-nodes', '-days', '1',
    '-subj', '/CN=localhost', '-addext', 'subjectAltName=DNS:localhost',
    '-keyout', 'key.pem', '-out', 'cert.pem'])
  const server = spawn('caddy', ['run', '--config', 'server.json'], {
    cwd, env, stdio: ['ignore', 'ignore', 'pipe'],
  })
  let errors = ''
  server.stderr.on('data', data => { errors = (errors + data).slice(-4000) })
  const stopped = once(server, 'close')
  const sample = (protocol, target = port, expected = protocol) => {
    fs.rmSync(path.join(cwd, 'response'), { force: true })
    const text = command('curl', request(target, protocol))
    return validate(expected, text, fs.readFileSync(path.join(cwd, 'response')), payload)
  }
  try {
    for (let attempt = 0; ; attempt++) {
      if (server.exitCode !== null || attempt === 100) throw new Error('Caddy startup failed: ' + errors)
      const ready = await new Promise(resolve => {
        const socket = net.createConnection(port, host)
        socket.once('connect', () => { socket.destroy(); resolve(true) })
        socket.once('error', () => resolve(false))
      })
      if (ready) break
      await sleep(50)
    }
    // Warm the server's file cache. Each transfer still gets a fresh curl.
    for (const protocol of pair) sample(protocol)
    const samples = []
    for (let i = 0; i < runs; i++) {
      for (const protocol of i % 2 ? [...pair].reverse() : pair) {
        samples.push({ run: i + 1, ...sample(protocol) })
      }
    }
    const median_ms = {}
    for (const protocol of pair) {
      const rows = samples.filter(row => row.protocol === protocol)
      median_ms[protocol] = median(rows.map(row => row.total_ms))
    }
    const fallback = []
    const control = pair[0]
    for (let i = 0; i <= runs; i++) {
      for (const mode of i % 2 ? ['direct', 'fallback'] : ['fallback', 'direct']) {
        const row = mode === 'fallback'
          ? await withProbe(tcpPort, () => sample('fallback', tcpPort, control))
          : sample(control, tcpPort)
        if (i) fallback.push({ run: i, mode, ...row })
      }
    }
    const fallback_median_ms = {}
    for (const mode of ['direct', 'fallback']) {
      const rows = fallback.filter(row => row.mode === mode)
      fallback_median_ms[mode] = median(rows.map(row => row.total_ms))
    }
    return {
      status: 'ok', fallback, fallback_median_ms, curl: version.split('\n')[0], caddy, openssl, platform: process.platform,
      cache: 'no-store', bytes: payload.length,
      sha256: createHash('sha256').update(payload).digest('hex'), samples, median_ms,
    }
  } finally {
    server.kill()
    await stopped
  }
}

async function main () {
  const runs = Number(process.argv[2] ?? 10)
  if (!Number.isInteger(runs) || runs < 1 || runs > 1000 || process.argv.length > 3) {
    throw new Error('usage: node tools/http3-bench.cjs [runs:1..1000]')
  }
  let tools
  try {
    tools = capabilities()
  } catch (error) {
    if (error.code !== 'ENOENT' || !error.syscall?.startsWith('spawnSync ')) throw error
    tools = { status: 'skipped', reason: 'missing ' + error.path }
  }
  if (tools.status === 'skipped') {
    console.log(JSON.stringify(tools))
    return
  }
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'mod-http3-'))
  try {
    console.log(JSON.stringify(await benchmark(cwd, runs, tools)))
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true })
  }
}

module.exports = { protocols, metadata, request, serverConfig, validate, median }
if (require.main === module) main().catch(error => { console.error(error); process.exitCode = 1 })
