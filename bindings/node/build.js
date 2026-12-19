'use strict'
// Build the native module with cargo and put it beside index.js as keptdb.node.
const { execFileSync } = require('node:child_process')
const { copyFileSync } = require('node:fs')
const { join } = require('node:path')

execFileSync('cargo', ['build', '--release'], { cwd: __dirname, stdio: 'inherit' })
const library = { darwin: 'libkeptdb_node.dylib', win32: 'keptdb_node.dll' }[process.platform] ?? 'libkeptdb_node.so'
copyFileSync(join(__dirname, 'target', 'release', library), join(__dirname, 'keptdb.node'))
console.log('built keptdb.node')
