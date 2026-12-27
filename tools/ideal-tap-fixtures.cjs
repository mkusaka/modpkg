// Partial projections of npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js
// :204 and :725 (ISC). Use checkout 7acc37758c66bd6c7fb04d80e21b61c2e886a71a.
// node tools/ideal-tap-fixtures.cjs /path/to/npm-cli > crates/arborist/tests/fixtures/ideal-tap.json
// Only the peer conflict and the independent update branches are included.
// Do not derive registry candidates from expected placements or vice versa.
'use strict'
const fs = require('node:fs')
const path = require('node:path')
const base = path.resolve(process.argv[2], 'workspaces/arborist')
const json = file => JSON.parse(fs.readFileSync(path.join(base, 'test/fixtures', file), 'utf8'))
const snapshots = fs.readFileSync(path.join(base,
  'tap-snapshots/test/arborist/build-ideal-tree.js.test.cjs'), 'utf8').replace(/\r\n/g, '\n').split('exports[')

function expected (label) {
  const source = snapshots.find(block => block.startsWith(
    '\x60test/arborist/build-ideal-tree.js TAP ' + label + ' 1\x60]'))
  // Decode only the data grammar for the three selected snapshots.
  return JSON.parse(source.slice(source.indexOf('ArboristNode'), source.lastIndexOf('}') + 1)
    .replace(/(ArboristNode|EdgeIn|EdgeOut|Map) \{/g, '{')
    .replace(/Array \[/g, '[')
    .replace(/ => /g, ': ')
    .replace(/^([ ]*)"edgesIn": Set \{\n([\s\S]*?)\n\1\},/gm,
      (_, spaces, body) => spaces + '"edgesIn": [\n' + body + '\n' + spaces + '],')
    .replace(/,\s*([\]}])/g, '$1'))
}

const versions = {
  tap: ['14.10.2-unbundled', '14.10.5', '14.10.8'],
  react: ['15.7.0', '16.12.0', '16.14.0'],
  ink: ['2.6.0', '2.7.1'],
  'react-reconciler': ['0.24.0'],
  treport: ['1.0.2'],
  'flow-remove-types': ['2.114.0', '2.136.0'],
  'flow-parser': ['0.114.0', '0.136.0'],
}
const registry = {}
for (const [name, pins] of Object.entries(versions)) {
  const pack = json('registry-mocks/content/' + name + '.json')
  const manifests = {}
  for (const pin of pins) {
    const { version, dist, dependencies, peerDependencies } = pack.versions[pin]
    manifests[pin] = { name, version, resolved: dist.tarball, integrity: dist.integrity,
      dependencies, peerDependencies }
  }
  registry[name] = { tags: pack['dist-tags'], versions: manifests }
}

function project (name, titles, keep) {
  function trim (object, field, parent) {
    if (!object[field]) return
    for (const key of Object.keys(object[field])) {
      if (!keep(parent, key)) delete object[field][key]
    }
    if (!Object.keys(object[field]).length) delete object[field]
  }

  const metadata = {}
  for (const [pkg, pack] of Object.entries(registry)) {
    if (!keep('', pkg)) continue
    metadata[pkg] = JSON.parse(JSON.stringify(pack))
    for (const manifest of Object.values(metadata[pkg].versions)) {
      trim(manifest, 'dependencies', pkg)
      trim(manifest, 'peerDependencies', pkg)
    }
  }

  function prune (node) {
    const owner = node.location ? node.name : ''
    trim(node, 'children', owner)
    trim(node, 'edgesOut', owner)
    delete node.bundleDependencies
    if (node.edgesIn) {
      node.edgesIn = node.edgesIn.filter(edge => {
        const parts = edge.from.split('node_modules/')
        return keep(parts.at(-1), node.name) &&
          parts.slice(1).every((part, i) => keep(parts[i].replace(/\/$/, ''), part.replace(/\/$/, '')))
      })
    }
    for (const child of Object.values(node.children || {})) prune(child)
    return node
  }
  const snapshots = titles.map(title => prune(expected(title)))
  return { root: json(name + '/package.json'), metadata, snapshots }
}

const collision = project('tap-react15-collision', [
  'tap vs react15 > build ideal tree with tap collision',
], (_, name) => ['tap', 'react', 'ink', 'react-reconciler', 'treport'].includes(name))
const flow = project('tap-and-flow', [
  'update tap and flow > update everything',
  'update tap and flow > update ink',
], (parent, name) => {
  if (parent === 'tap' && ['ink', 'react-reconciler'].includes(name)) return false
  return name !== 'treport' && Object.hasOwn(versions, name)
})
flow.lock = json('tap-and-flow/package-lock.json')
for (const [name, pkg] of Object.entries(flow.lock.dependencies)) {
  if (!flow.metadata[name]) {
    delete flow.lock.dependencies[name]
    continue
  }
  delete pkg.dependencies
  for (const dep of Object.keys(pkg.requires || {})) {
    if (!flow.metadata[dep] || (name === 'tap' && dep === 'ink')) delete pkg.requires[dep]
  }
  if (pkg.requires && !Object.keys(pkg.requires).length) delete pkg.requires
}
console.log(JSON.stringify({ collision, flow }, null, 2))
