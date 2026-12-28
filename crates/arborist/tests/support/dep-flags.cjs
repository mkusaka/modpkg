// Compare Rust results with the pinned implementation using real Node edges.
const assert = require('node:assert/strict')
const { resolve, dirname, basename } = require('node:path')
const fromNpm = require('node:module').createRequire(process.argv[1])
const { Node, Link } = fromNpm('@npmcli/arborist')
const lib = dirname(fromNpm.resolve('@npmcli/arborist'))
const calculate = require(resolve(lib, 'calc-dep-flags.js'))
// Node may put stdin into nonblocking mode when run with -e. Consume
// the complete stream before comparing graphs larger than a pipe buffer.
require('node:stream/consumers').json(process.stdin).then(cases => {
  assert.equal(cases.length, 2000)
  for (const [packages, actual] of cases) {
    const root = new Node({ path: resolve('root'), pkg: packages[''] })
    const parents = new Map([['', root]])
    for (const [path, pkg] of Object.entries(packages)) {
      if (path === 'packages/shared') {
        continue
      }
      if (path) {
        const parent = parents.get(path.split('/node_modules/').slice(0, -1).join('/node_modules/'))
        assert.ok(parent, path)
        if (pkg.link) {
          if (!parents.has(pkg.resolved)) {
            parents.set(pkg.resolved, new Node({
              fsParent: root,
              path: resolve(root.path, pkg.resolved),
              pkg: packages[pkg.resolved],
            }))
          }
          parents.set(path, new Link({ parent, name: basename(path), target: parents.get(pkg.resolved) }))
        } else {
          parents.set(path, new Node({ parent, name: basename(path), pkg }))
        }
      }
    }
    for (const node of root.inventory.values()) {
      node.resetDepFlags()
    }
    calculate(root)
    const expected = {}
    for (const node of root.inventory.values()) {
      const omit = []
      for (let mask = 0; mask < 8; mask++) {
        const fields = ['dev', 'optional', 'peer'].filter((_, bit) => mask & (1 << bit))
        omit.push(node.shouldOmit(new Set(fields)))
      }
      const flags = [node.dev, node.optional, node.devOptional, node.peer, node.extraneous]
      expected[node.location] = [flags, omit]
    }
    assert.deepEqual(actual, expected, JSON.stringify(packages))
  }
}).catch(error => {
  console.error(error)
  process.exitCode = 1
})
