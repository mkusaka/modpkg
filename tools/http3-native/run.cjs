#!/usr/bin/env node
'use strict'

// Optional local transport experiment. Bind both listeners to IPv4 loopback.
const assert = require('node:assert/strict')
const { spawn, spawnSync } = require('node:child_process')
const { once } = require('node:events')
const fs = require('node:fs')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')
const { setTimeout: sleep } = require('node:timers/promises')
const { metadata, serverConfig, median } = require('../http3-bench.cjs')

const host = '127.0.0.1'

async function localPort () {
  const server = net.createServer()
  server.listen(0, host)
  await once(server, 'listening')
  const { port } = server.address()
  await new Promise(resolve => server.close(resolve))
  return port
}

function fixture (port, tcpPort) {
  const config = serverConfig(port, tcpPort)
  for (const server of Object.values(config.apps.http.servers)) {
    // The native registry fetch sends an ordinary, anonymous GET.
    server.routes[0].match = [{ path: ['/fixture'], method: ['GET'] }]
    server.logs = {}
    server.tls_connection_policies = [{ default_sni: 'localhost' }]
  }
  return config
}

function check (samples, logs, runs) {
  assert.equal(samples.length, runs * 6)
  assert.equal(logs.length, samples.length + 2, 'unexpected number of HTTP requests')
  const warm = new Map()
  const totals = {}
  const bytes = Buffer.byteLength(metadata())
  for (const [i, { request: req, status, size }] of logs.entries()) {
    assert.equal(req.remote_ip, host)
    assert.equal(req.method, 'GET')
    assert.equal(req.uri, '/fixture')
    assert.equal(status, 200)
    assert.equal(size, bytes)
    for (const key of Object.keys(req.headers)) {
      assert.doesNotMatch(key, /^(?:authorization|cookie|npm-otp|proxy-authorization)$/i)
    }
    const sample = samples[i - 2]
    const h3 = sample ? sample.candidate && sample.mode !== 'tcp-only' : i === 1
    assert.equal(req.proto, h3 ? 'HTTP/3.0' : 'HTTP/1.1')
    // Each pooled request must use the corresponding warm-up socket.
    assert.ok(req.remote_port)
    if (!sample) {
      warm.set(req.proto, req.remote_port)
      continue
    }
    const index = i - 2
    assert.equal(sample.trial, Math.floor(index / 6))
    assert.equal(sample.mode, ['fresh', 'pooled', 'tcp-only'][Math.floor(index / 2) % 3])
    assert.equal(sample.candidate, (sample.trial + index) % 2 === 1)
    if (sample.mode === 'pooled') assert.equal(req.remote_port, warm.get(req.proto))
    if (sample.mode === 'fresh') assert.notEqual(req.remote_port, warm.get(req.proto))
    assert.ok(Number.isFinite(sample.total_ms) && sample.total_ms >= 0)
    const key = sample.mode + (sample.candidate ? '-candidate' : '-control')
    ;(totals[key] ??= []).push(sample.total_ms)
  }
  assert.equal(Object.keys(totals).length, 6)
  return Object.fromEntries(Object.entries(totals).map(([key, values]) => {
    assert.equal(values.length, runs)
    return [key, median(values)]
  }))
}

async function run (cwd, binary, runs) {
  const env = { PATH: process.env.PATH, HOME: cwd, TMPDIR: cwd, LC_ALL: 'C' }
  const command = (file, args) => {
    const result = spawnSync(file, args, { cwd, env, encoding: 'utf8', timeout: 120000 })
    if (result.error) throw result.error
    if (result.status !== 0) throw new Error(file + ': ' + result.stderr)
    return result.stdout
  }
  const ca = name => command('openssl', ['req', '-newkey', 'rsa:2048', '-x509', '-nodes',
    '-days', '1', '-subj', '/CN=' + name, '-addext', 'basicConstraints=critical,CA:TRUE',
    '-keyout', name + '.key', '-out', name + '.pem'])
  ca('ca')
  ca('other')
  command('openssl', ['req', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=localhost',
    '-keyout', 'key.pem', '-out', 'server.csr'])
  const write = (file, data) => fs.writeFileSync(path.join(cwd, file), data)
  write('extensions', 'subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n')
  command('openssl', ['x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key',
    '-CAcreateserial', '-days', '1', '-extfile', 'extensions', '-out', 'cert.pem'])
  const port = await localPort()
  let tcpPort = await localPort()
  while (port === tcpPort) tcpPort = await localPort()
  fs.mkdirSync(path.join(cwd, 'public'))
  write('public/fixture', metadata())
  write('server.json', JSON.stringify(fixture(port, tcpPort)))
  const version = command('caddy', ['version']).trim()
  const logfile = path.join(cwd, 'server.log')
  const fd = fs.openSync(logfile, 'w')
  const server = spawn('caddy', ['run', '--config', 'server.json'], {
    cwd, env, stdio: ['ignore', 'ignore', fd],
  })
  fs.closeSync(fd)
  const stopped = once(server, 'close')
  try {
    for (let attempt = 0; ; attempt++) {
      if (server.exitCode !== null || attempt === 100) throw new Error('Caddy failed to start')
      const socket = net.connect(port, host)
      const ready = await once(socket, 'connect').then(() => true, () => false)
      socket.destroy()
      if (ready) break
      await sleep(30)
    }
    const result = JSON.parse(command(binary, [String(port), String(tcpPort), String(runs)]))
    const logs = fs.readFileSync(logfile, 'utf8').trim().split('\n')
      .map(line => JSON.parse(line)).filter(row => row.logger?.startsWith('http.log.access'))
    result.median_ms = check(result.samples, logs, runs)
    result.caddy = version
    result.bytes = Buffer.byteLength(metadata())
    console.log(JSON.stringify(result))
  } catch (error) {
    console.error(fs.readFileSync(logfile, 'utf8').slice(-2500))
    throw error
  } finally {
    server.kill()
    await stopped
  }
}

async function main () {
  const binary = path.resolve(process.argv[2])
  const runs = Number(process.argv[3] || 10)
  assert.ok(Number.isInteger(runs) && runs >= 1 && runs <= 100)
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'mod-native-http3-'))
  try {
    await run(cwd, binary, runs)
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true })
  }
}

module.exports = { check, fixture }
if (require.main === module) main().catch(error => { console.error(error); process.exitCode = 1 })
