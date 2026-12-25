#!/usr/bin/env node
'use strict';

// Runs the recorder binary for this machine, passing the command line through
// unchanged and giving back its exit status. Standard input, output and error
// are inherited, so the agent's traffic goes to the binary's own file
// descriptors and no bytes pass through Node.

const { spawnSync } = require('node:child_process');
const os = require('node:os');
const { resolveBinary } = require('../lib/binary-path.js');

const resolved = resolveBinary();

if (!resolved.path) {
  process.stderr.write(resolved.message);
  process.exit(1);
}

const result = spawnSync(resolved.path, process.argv.slice(2), { stdio: 'inherit' });

if (result.error) {
  process.stderr.write(`Could not start ${resolved.path}: ${result.error.message}\n`);
  process.exit(1);
}

if (result.signal) {
  const number = os.constants.signals[result.signal];
  process.exit(number ? 128 + number : 1);
}

process.exit(result.status === null ? 1 : result.status);
