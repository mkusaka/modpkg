// Parse pinned test files as data. Never execute upstream fixtures.
const fs = require('node:fs')
const acorn = require('internal/deps/acorn/acorn/dist/acorn')

function declarations (source) {
  const tree = acorn.parse(source, {
    locations: true,
    ecmaVersion: 'latest',
    sourceType: 'script', allowImportExportEverywhere: true, allowAwaitOutsideFunction: true,
    allowReturnOutsideFunction: true,
  })
  const records = []
  function visit (node, parent, loop) {
    if (!node || !node.type) return
    if (node.type === 'CallExpression') {
      const callee = node.callee
      const receiver = callee.object
      const directTap = receiver?.type === 'CallExpression' &&
        receiver.callee.type === 'Identifier' && receiver.callee.name === 'require' &&
        receiver.arguments.length === 1 && receiver.arguments[0].type === 'Literal' &&
        receiver.arguments[0].value === 'tap'
      const selector = callee.type === 'Identifier' ? callee.name
        : callee.type === 'MemberExpression' && !callee.computed &&
          (['t', 'tap', 'rhTest'].includes(callee.object.name) || directTap) && callee.property.name
      // A fixture callback can also be named test. Passing TAP as its
      // first argument invokes that callback inside an existing registration.
      const callback = callee.type === 'Identifier' && selector === 'test' &&
        node.arguments[0]?.type === 'Identifier' && node.arguments[0].name === 't'
      if (!callback && ['test', 'skip', 'todo', 'only'].includes(selector)) {
        const arg = node.arguments[0]
        const title = arg?.type === 'Literal' ? arg.value
          : arg?.type === 'TemplateLiteral' && !arg.expressions.length ? arg.quasis[0].value.cooked : null
        const record = {
          line: node.loc.start.line,
          column: node.loc.start.column + 1,
          name: title ?? (arg ? source.slice(arg.start, arg.end).split('\n')[0] : '(anonymous)'),
          dynamic: title == null || loop,
          kind: selector,
          suite: false,
        }
        if (parent) parent.suite = true
        records.push(record)
        parent = record
      }
    }
    const repeated = loop || /^(For|While|DoWhile)/.test(node.type) ||
      (node.type === 'CallExpression' && ['map', 'forEach'].includes(node.callee.property?.name))
    for (const child of Object.values(node)) {
      if (Array.isArray(child)) child.forEach(value => visit(value, parent, repeated))
      else if (child?.type) visit(child, parent, repeated)
    }
  }
  visit(tree, null, false)
  return records
}

const files = JSON.parse(fs.readFileSync(0, 'utf8'))
for (const file of files) {
  try {
    file.records = declarations(file.source)
  } catch (error) {
    throw new Error(file.file + ': ' + error.message)
  }
  delete file.source
}
process.stdout.write(JSON.stringify(files))
