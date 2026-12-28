// Fixture projections of npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js
// :204, :725 and :841 (ISC). Use checkout 7acc37758c66bd6c7fb04d80e21b61c2e886a71a.
// node tools/ideal-tap-fixtures.cjs /path/to/npm-cli > crates/arborist/tests/fixtures/ideal-tap.json
// Add --full-collision or --full-flow to replay the complete TAP snapshots.
// Default output keeps a subset of branches for routine offline Rust tests.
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
  // Decode only the data grammar for the selected snapshots.
  return JSON.parse(source.slice(source.indexOf('ArboristNode'), source.lastIndexOf('}') + 1)
    .replace(/(ArboristNode|EdgeIn|EdgeOut|Map) \{/g, '{')
    .replace(/Array \[/g, '[')
    .replace(/ => /g, ': ')
    .replace(/^([ ]*)"edgesIn": Set \{\n([\s\S]*?)\n\1\},/gm,
      (_, spaces, body) => spaces + '"edgesIn": [\n' + body + '\n' + spaces + '],')
    .replace(/,\s*([\]}])/g, '$1'))
}

// The caller supplies the force-approved NYC release via the pinned tag.
// Keep the compatible mkdirp range unchanged and resolve both requests.
if (process.argv[3] === '--project-nyc') {
  const root = json('audit-nyc-mkdirp/package.json')
  const lock = json('audit-nyc-mkdirp/package-lock.json')
  const old = lock.dependencies.nyc
  old.requires = { mkdirp: old.requires.mkdirp }
  old.dependencies = { mkdirp: old.dependencies.mkdirp, minimist: old.dependencies.minimist }
  const pins = {
    nyc: [old.version, 'latest'],
    mkdirp: [lock.dependencies.mkdirp.version, 'legacy', 'latest'],
    minimist: [lock.dependencies.minimist.version, 'latest'],
    'make-dir': ['latest'],
    semver: ['6.3.0', 'latest'],
  }
  const metadata = {}
  for (const [name, requests] of Object.entries(pins)) {
    const pack = json('registry-mocks/content/' + name + '.min.json')
    const tags = pack['dist-tags']
    const versions = {}
    for (const request of requests) {
      const { version, dist, dependencies } = pack.versions[tags[request] || request]
      const manifest = { name, version, resolved: dist.tarball, integrity: dist.integrity }
      const deps = Object.entries(dependencies || {}).filter(([key]) => Object.hasOwn(pins, key))
      if (deps.length) manifest.dependencies = Object.fromEntries(deps)
      versions[version] = manifest
    }
    metadata[name] = { tags, versions }
  }
  const snapshot = expected('force a new nyc (and update mkdirp nicely) > must match snapshot')
  for (const [name, node] of Object.entries(snapshot.children)) {
    if (!Object.hasOwn(pins, name)) {
      delete snapshot.children[name]
      continue
    }
    node.edgesIn = node.edgesIn.filter(edge =>
      !edge.from || Object.hasOwn(pins, edge.from.replace(/^node_modules\//, '')))
    for (const key of Object.keys(node.edgesOut || {})) {
      if (!Object.hasOwn(pins, key)) delete node.edgesOut[key]
    }
  }
  fs.writeFileSync(1, JSON.stringify({ root, lock, metadata, snapshot }, null, 2) + '\n')
  process.exit(0)
}

// The CI replay resolves requests from the whole mock registry. Build the
// file index without inspecting the expected graph, even for scoped names.
// Keep only paths here so Rust can read packuments on demand.
if (['--full-collision', '--full-flow', '--full-nyc'].includes(process.argv[3])) {
  const registry = Object.create(null)
  const index = dir => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const file = path.join(dir, entry.name)
      if (entry.isDirectory()) {
        index(file)
      } else if (entry.isFile() && entry.name.endsWith('.min.json')) {
        const { name, versions } = JSON.parse(fs.readFileSync(file, 'utf8'))
        if (typeof name === 'string' && versions) {
          registry[name] ??= []
          registry[name].push(file)
        }
      }
    }
  }
  index(path.join(base, 'test/fixtures/registry-mocks/content'))
  const result = process.argv[3] === '--full-nyc' ? {
    registry,
    root: json('audit-nyc-mkdirp/package.json'),
    lock: json('audit-nyc-mkdirp/package-lock.json'),
    latest: json('registry-mocks/content/nyc.min.json')['dist-tags'].latest,
    snapshot: expected('force a new nyc (and update mkdirp nicely) > must match snapshot'),
  } : process.argv[3] === '--full-flow' ? {
    registry,
    root: json('tap-and-flow/package.json'),
    lock: json('tap-and-flow/package-lock.json'),
    all: expected('update tap and flow > update everything'),
    ink: expected('update tap and flow > update ink'),
  } : {
    registry,
    root: json('tap-react15-collision/package.json'),
    snapshot: expected('tap vs react15 > build ideal tree with tap collision'),
  }
  fs.writeFileSync(1, JSON.stringify(result) + '\n')
  process.exit(0)
}

const versions = {
  tap: ['14.10.2-unbundled', '14.10.5', '14.10.8'],
  react: ['15.7.0', '16.12.0', '16.14.0', '17.0.1'],
  ink: ['2.6.0', '2.7.1'],
  'react-reconciler': ['0.24.0'],
  treport: ['1.0.2'],
  'flow-remove-types': ['2.114.0', '2.136.0'],
  'flow-parser': ['0.114.0', '0.136.0'],
}
// Candidate pairs come from the previous lock and the registry's latest
// tag, even when the latter is outside the dependency's requested range.
const flowLock = json('tap-and-flow/package-lock.json')
const branches = [
  'anymatch', 'arg', 'async-hook-domain', 'balanced-match',
  'binary-extensions', 'bind-obj-methods', 'brace-expansion', 'braces',
  'browser-process-hrtime', 'buffer-from', 'chokidar', 'color-support',
  'concat-map', 'diff', 'diff-frag', 'esm',
  'fill-range', 'findit', 'foreground-child', 'fs-exists-cached',
  'fs.realpath', 'function-loop', 'glob', 'glob-parent',
  'imurmurhash', 'inflight', 'inherits', 'is-binary-path',
  'is-extglob', 'is-glob', 'is-number', 'is-typedarray',
  'isexe', 'jackspeak', 'make-error', 'minimatch',
  'node-modules-regexp', 'normalize-path', 'once', 'opener',
  'own-or', 'own-or-env', 'path-is-absolute', 'picomatch',
  'pirates', 'readdirp', 'rimraf', 'source-map-support',
  'stack-utils', 'tcompare', 'to-regex-range', 'trivial-deferred',
  'ts-node', 'typedarray-to-buffer', 'vlq', 'which',
  'wrappy', 'write-file-atomic', 'yapool', 'yn',
  'arrify', 'auto-bind', 'ci-info', 'cli-cursor',
  'is-ci', 'js-tokens', 'lodash.throttle', 'loose-envify',
  'mimic-fn', 'object-assign', 'onetime', 'prop-types',
  'react-is', 'restore-cursor', 'scheduler', 'signal-exit',
  'yoga-layout-prebuilt',
]
for (const name of branches) {
  const pack = json('registry-mocks/content/' + name + '.json')
  versions[name] = [...new Set([flowLock.dependencies[name].version, pack['dist-tags'].latest])]
}
// Also include the newest stable 8.x ts-node release. Its latest tag
// moved to 9.x while tap still required the previous major.
versions['ts-node'].push('8.10.2')
// The React 15 production branch is absent from the flow lock. Include
// latest plus the newest compatible old line where a parent needs one.
const react15 = {
  'create-react-class': null,
  fbjs: '0.8.17',
  'core-js': '1.2.7',
  'isomorphic-fetch': '2.2.1',
  promise: '7.3.1',
  setimmediate: null,
  'ua-parser-js': null,
  'node-fetch': '1.7.3',
  'whatwg-fetch': null,
  asap: null,
  encoding: null,
  'is-stream': '1.1.0',
  'iconv-lite': null,
  'safer-buffer': null,
}
for (const [name, compatible] of Object.entries(react15)) {
  const pack = json('registry-mocks/content/' + name + '.json')
  const latest = pack['dist-tags'].latest
  versions[name] = compatible ? [compatible, latest] : [latest]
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
      if (!keep(parent, key, object.version)) delete object[field][key]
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
  // Reject incomplete projections instead of silently losing a provider or
  // keeping reverse edges originating in an excluded branch.
  for (const root of snapshots) {
    const nodes = new Map()
    function visit (node) {
      nodes.set(node.location, node)
      for (const child of Object.values(node.children || {})) visit(child)
    }
    visit(root)
    for (const node of nodes.values()) {
      const source = node.location
        ? metadata[node.name].versions[node.version]
        : json(name + '/package.json')
      const declared = {
        ...source.dependencies, ...source.devDependencies, ...source.peerDependencies,
      }
      const edges = node.edgesOut || {}
      if (Object.keys(declared).length !== Object.keys(edges).length) {
        throw new Error('Incomplete declarations at ' + node.location)
      }
      for (const edge of Object.values(edges)) {
        const provider = nodes.get(edge.to)
        if (declared[edge.name] !== edge.spec ||
            !provider?.edgesIn?.some(e => e.from === node.location && e.spec === edge.spec)) {
          throw new Error('Missing provider of ' + edge.name + ' at ' + node.location)
        }
      }
      for (const edge of node.edgesIn || []) {
        if (nodes.get(edge.from)?.edgesOut?.[edge.name]?.to !== node.location) {
          throw new Error('Unexpected consumer of ' + node.location + ' at ' + edge.from)
        }
      }
    }
  }
  return { root: json(name + '/package.json'), metadata, snapshots }
}

const collision = project('tap-react15-collision', [
  'tap vs react15 > build ideal tree with tap collision',
], (_, name) => Object.hasOwn(versions, name))
// Every production edge of the collision fixture must survive projection.
// Keep the development graph partial until all hoisting competitors exist.
const full = expected('tap vs react15 > build ideal tree with tap collision')
const queue = [full]
for (const node of queue) {
  queue.push(...Object.values(node.children || {}))
  if (node.dev || node.isProjectRoot) continue
  const projected = collision.snapshots[0].children[node.name]
  if (projected?.location !== node.location ||
      JSON.stringify(projected.edgesOut) !== JSON.stringify(node.edgesOut)) {
    throw new Error('Missing production branch: ' + node.location)
  }
}
const flow = project('tap-and-flow', [
  'update tap and flow > update everything',
  'update tap and flow > update ink',
], (parent, name, version) => {
  // The flow lock projection omits embedded packages. Remove those same
  // packages and the direct requests they satisfy from the pinned tap
  // projection only. Newer tap resolves signal-exit outside the archive.
  if (parent === 'tap' && version === flowLock.dependencies.tap.version &&
      flowLock.dependencies.tap.dependencies[name]?.bundled) return false
  if (parent === 'tap' && ['ink', 'react-reconciler'].includes(name)) return false
  return name !== 'treport' && !Object.hasOwn(react15, name) && Object.hasOwn(versions, name)
})
flow.lock = flowLock
for (const [name, pkg] of Object.entries(flow.lock.dependencies)) {
  if (!flow.metadata[name]) {
    delete flow.lock.dependencies[name]
    continue
  }
  for (const dep of Object.keys(pkg.requires || {})) {
    if (!flow.metadata[dep] || pkg.dependencies?.[dep]?.bundled ||
        (name === 'tap' && dep === 'ink')) delete pkg.requires[dep]
  }
  delete pkg.dependencies
  if (pkg.requires && !Object.keys(pkg.requires).length) delete pkg.requires
}
console.log(JSON.stringify({ collision, flow }, null, 2))
