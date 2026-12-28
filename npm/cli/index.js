'use strict'

// npm/cli index.js retains the CLI entry but rejects programmatic use.
if (require.main !== module) {
  throw new Error('The programmatic API was removed in npm v8.0.0')
}
require('./bin/mod.cjs')
