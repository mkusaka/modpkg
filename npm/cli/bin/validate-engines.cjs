'use strict'

// Keep this bootstrap parseable before loading the platform-specific launcher.
module.exports = function validateEngines (runtime, metadata, start) {
  const node = runtime.version
  const npm = 'v' + metadata.version
  const engines = metadata.engines.node
  const name = metadata.name
  const support = 'This version of ' + name + ' supports the following node versions: `' +
    engines + '`. You can find the latest version at https://nodejs.org/.'
  const unsupportedMessage = name + ' ' + npm + ' does not support Node.js ' + node + '. ' + support
  function syntaxError (error) {
    off()
    if (!(error instanceof SyntaxError)) throw error
    console.error('ERROR: ' + name + ' ' + npm + ' is known not to run on Node.js ' +
      node + '.  ' + support + '\n\nERROR:')
    console.error(error)
    runtime.exit(1)
  }
  function off () {
    runtime.removeListener('uncaughtException', syntaxError)
    runtime.removeListener('unhandledRejection', syntaxError)
  }
  runtime.on('uncaughtException', syntaxError)
  runtime.on('unhandledRejection', syntaxError)
  return start({ node, npm, engines, unsupportedMessage, off })
}
