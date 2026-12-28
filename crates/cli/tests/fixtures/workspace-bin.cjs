// npm/cli workspaces/arborist/test/arborist/rebuild.js:1827.
// A workspace owns its generated bin. The postinstall command must find
// this exact file on PATH after prepare, including on repeated installs.
'use strict'
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const e = process.env
const event = e.npm_lifecycle_event
const root = fs.realpathSync(e.INIT_CWD)
const relative = file => path.relative(root, file).split(path.sep).join('/')
assert.equal(fs.realpathSync(e.npm_config_local_prefix), root)
assert.equal(fs.realpathSync(e.npm_package_json), fs.realpathSync('package.json'))
assert.equal(e.npm_package_name, 'app')
assert.equal(e.npm_package_version, '1.0.0')
assert.equal(relative(fs.realpathSync('.')), 'packages/app')
if (event === 'prepare') {
  fs.writeFileSync('generated.cjs', "#!/usr/bin/env node\nrequire('./record.cjs')\n")
}
if (event === 'postinstall') {
  assert.equal(fs.realpathSync(process.argv[1]), fs.realpathSync('generated.cjs'))
  assert.deepEqual(process.argv.slice(2), ['from workspace'])
}
const flags = ['dev', 'optional', 'dev_optional', 'peer'].map(k => e['npm_package_' + k])
const bins = e.PATH.split(path.delimiter).slice(0, 3).map(relative)
const row = [event, e.npm_command, e.npm_lifecycle_script, relative(e.npm_package_json), flags, bins]
fs.appendFileSync('events', JSON.stringify(row) + '\n')
