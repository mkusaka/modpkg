'use strict'
// Copyright (c) npm, Inc. See crates/config/LICENSE (ISC).
// Source revision 7acc37758c66bd6c7fb04d80e21b61c2e886a71a.
// Rebuild the embedded npm reference from a pinned npm/cli checkout. Read
// definition literals only. Never execute the checkout or load local config.
const fs = require('node:fs')
const path = require('node:path')
const source = fs.readFileSync(path.join(process.argv[2], 'workspaces/config/lib/definitions/definitions.js'), 'utf8').replaceAll('\r\n', '\n')
const definitions = {}
for (const [, name, body] of source.matchAll(/new Definition\('([^']+)', \{([\s\S]*?)\n  \}\),?/g)) {
  const text = key => {
    const raw = body.split('\n    ' + key + ': ')[1]
    if (!raw) return
    if (raw.startsWith("'")) return raw.slice(1, raw.indexOf("',"))
    return raw.match(/^`((?:\\.|[^`])*)`/)[1]
      .replaceAll('\\`', '`').replaceAll('\\\\', '\\')
      .replace('${5 * 60 * 1000}', '300000')
  }
  const scalar = v => {
    if (v.startsWith("'")) return v.slice(1, -1)
    if (/^(null|false|true|\d+)$/.test(v)) return JSON.parse(v)
    return ({ path: 'Path', url: 'URL', Semver: 'SemVer' })[v] ?? v
  }
  const raw = body.match(/^    type: (\[[^\]]*\]|[^,\n]+),/m)[1]
  const type = raw.startsWith('[')
    ? raw.slice(1, -1).split(',').map(v => v.trim()).filter(Boolean).map(scalar)
    : scalar(raw)
  let defaultDescription = text('defaultDescription')
  // Normalize locale-dependent Unicode help to the npm snapshot locale.
  let value = name === 'unicode' || name === 'foreground-scripts' ? false : null
  if (!defaultDescription) {
    const expr = body.match(/^    default: ([^,]+),/m)[1]
    if (expr === 'Infinity') defaultDescription = expr
    else if (expr === '[]') value = []
    else if (expr === '15 * 60') value = 900
    else value = expr.split(/\s+\+\s+/).map(scalar).reduce((a, b) => a + b)
  }
  const exclusive = body.match(/^    exclusive: \[([^\]]+)\]/m)?.[1].split(', ').map(scalar)
  definitions[name] = {
    type, default: value, defaultDescription, typeDescription: text('typeDescription'),
    short: body.match(/^    short: '([^']+)',/m)?.[1], hint: text('hint'), usage: text('usage'),
    description: text('description'), deprecated: text('deprecated'), exclusive,
    envExport: /^    envExport: false/m.test(body) ? false : undefined,
    flatten: /^    flatten\b/m.test(body)
  }
}
if (Object.keys(definitions).length !== 191) throw Error('Unexpected npm definitions')
const json = '[\n' + Object.entries(definitions)
  .map(([k, v]) => '  ' + JSON.stringify([k, v]))
  .join(',\n') + '\n]\n'
fs.writeFileSync(path.resolve(__dirname, '../crates/config/src/reference.json'), json)
