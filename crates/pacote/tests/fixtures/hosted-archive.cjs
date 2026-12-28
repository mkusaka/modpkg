// Exercise pacote's hosted Git extraction policy against a synthetic archive.
const { createServer } = require('node:http')
const { createRequire } = require('node:module')
const { readFileSync } = require('node:fs')
const { join } = require('node:path')
const [oracle, archive, dest, integrity] = process.argv.slice(2)
const npm = createRequire(oracle)
if (npm('../package.json').version !== '12.2.3') {
  throw new Error('Expected npm 12.2.3')
}
const { RemoteFetcher } = npm('pacote')
const bytes = readFileSync(archive)
let requests = 0
const server = createServer((req, res) => {
  if (req.method !== 'GET' || req.url !== '/snapshot.tgz') {
    res.writeHead(404).end()
    return
  }
  requests++
  res.writeHead(200, { 'Content-Type': 'application/octet-stream' }).end(bytes)
})
server.listen(0, '127.0.0.1', async () => {
  const origin = 'http://127.0.0.1:' + server.address().port
  try {
    await new RemoteFetcher(origin + '/snapshot.tgz', {
      allowGitIgnore: true,
      integrity,
      registry: origin,
      cache: join(dest, '..', 'cache'),
      fetchRetries: 0,
      timeout: 10000,
    }).extract(dest)
    if (requests !== 1) {
      throw new Error('Expected exactly one local archive request')
    }
  } finally {
    server.close()
    server.closeAllConnections()
  }
})
