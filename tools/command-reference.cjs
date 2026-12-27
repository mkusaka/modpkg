'use strict'
// Metadata derived from npm/cli 7acc37758c66bd6c7fb04d80e21b61c2e886a71a
// (Artistic-2.0). Read only source literals. Do not import the checkout.
const fs = require('node:fs')
const path = require('node:path')
const root = path.join(process.argv[2], 'lib')
const read = key => fs.readFileSync(path.join(root, key + '.js'), 'utf8').replaceAll('\r\n', '\n')
const local = new Set('completion deprecate doctor edit explain explore get help help-search ping prefix restart root set start stop test undeprecate whoami'.split(' '))
const parents = {
  ArboristWorkspaceCmd: 'arborist-cmd',
  PackageUrlCmd: 'package-url-cmd',
  AllowScriptsCmd: 'utils/allow-scripts-cmd',
  LifecycleCmd: 'lifecycle-cmd',
  CI: 'commands/ci',
  Install: 'commands/install',
  LS: 'commands/ls',
  Deprecate: 'commands/deprecate'
}
const literal = (source, key) => source.match(new RegExp('static ' + key +
  " = (\\[(?:'(?:\\\\.|[^'])*'|[^'\\]])*\\])"))?.[1]
const strings = array => [...(array || '').matchAll(/'((?:\\.|[^'])*)'/g)]
  .map(m => m[1].replaceAll("\\'", "'"))
const description = source => source.match(/static description = '(.+)'/)?.[1]
const arborist = literal(read('arborist-cmd'), 'params')
const rows = []
for (const file of fs.readdirSync(path.join(root, 'commands')).sort()) {
  if (!file.endsWith('.js')) continue
  const key = file.slice(0, -3)
  const source = read('commands/' + key)
  const parent = source.match(/class \w+ extends (\w+)/)?.[1]
  const base = parents[parent] ? read(parents[parent]) : ''
  const title = description(source) || description(base)
  if (!title) throw Error('Missing command description for ' + key)
  const raw = literal(source, 'params') || literal(base, 'params') || '[]'
  const params = strings(raw.replace('...super.params', arborist))
  let syntax = strings(literal(source, 'usage') || literal(base, 'usage')).join('\n')
  if (key === 'doctor') {
    const groups = [...source.matchAll(/groups: (\[.*?\])/g)].flatMap(m => strings(m[1]))
    syntax = [...new Set(groups)].filter(v => v !== 'ping').map(v => '[' + v + ']').join(' ')
  }
  const workspaces = /static workspaces = true/.test(source + base) ||
    ['CI', 'Install', 'LS'].includes(parent)
  const values = [title, syntax, params, workspaces, local.has(key)]
  rows.push('  ' + JSON.stringify(key) + ': ' + JSON.stringify(values))
}
if (rows.length !== 66) throw Error('Unexpected command count')
const destination = path.resolve(__dirname, '../crates/cli/src/commands/help/topics.json')
fs.writeFileSync(destination, '{\n' + rows.join(',\n') + '\n}\n')
