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

const localFlag = body => {
  const required = body.includes('required: true') ? ' (required)' : ''
  const title = body.match(/description: ['"](.*?)['"],/)[1]
  return title + required
}
const trust = read('trust-cmd')
const grouped = {}
for (const name of ['stage', 'trust']) {
  const source = read('commands/' + name + '/index')
  const children = []
  for (const [, sub] of source.matchAll(/^    (\w+): require/gm)) {
    const child = read('commands/' + name + '/' + sub)
    const owner = child.includes('static usage = Publish.usage') ? read('commands/publish') : child
    const flags = strings(literal(owner, 'params')).map(key => [key, null])
    const options = child.match(/static definitions = \[([\s\S]*?)\n  \]/)?.[1] || ''
    for (const [, key, body] of options.matchAll(/new Definition\('([^']+)', \{([\s\S]*?)\n    \}\)/g)) {
      flags.push([key, localFlag(body)])
    }
    for (const [, key] of options.matchAll(/trustDefinitions\['([^']+)'\]/g)) {
      const body = trust.split("new Definition('" + key + "', {")[1].split('\n  })')[0]
      flags.push([key, localFlag(body)])
    }
    for (const [, key] of options.matchAll(/globalDefinitions(?:\.|\[')([\w-]+)/g)) {
      flags.push([key, null])
    }
    const syntax = strings(literal(owner, 'usage'))
    if (syntax.length !== 1 || !flags.length) throw Error('Unexpected subcommand ' + sub)
    children.push([sub, description(child), syntax[0], flags])
  }
  grouped[name] = [description(source), !source.includes('static usage = null'), children]
}
fs.writeFileSync(path.join(path.dirname(destination), 'subcommands.json'), JSON.stringify(grouped, null, 2) + '\n')
