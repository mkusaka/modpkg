#!/usr/bin/env node
'use strict'
const validate = require('./validate-engines.cjs')
validate(process, require('../package.json'), function (check) {
  if (process.platform === 'linux' && (!process.report || !process.report.getReport)) {
    check.off()
    console.error(check.unsupportedMessage)
    process.exitCode = 1
    return
  }
  require('./launch.cjs')
  check.off()
})
