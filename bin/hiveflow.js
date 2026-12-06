#!/usr/bin/env node
// Launcher for `npm install -g @hiveflow/cli`. npm installs only the optional
// dependency that matches this os/cpu (@hiveflow/cli-<platform>-<arch>, a package with
// just the native binary); this file finds it and runs it with the same arguments.
// With no binary for this platform (or `--omit=optional`) it falls back to the bash CLI
// shipped in this package (hiveflow.sh + lib/). See docs/rust-port/DISTRIBUTION.md.
'use strict';

const { spawn } = require('child_process');
const path = require('path');

const root = path.join(__dirname, '..');
const exe = process.platform === 'win32' ? 'hiveflow.exe' : 'hiveflow';
const pkg = `@hiveflow/cli-${process.platform}-${process.arch}`;

function findBinary() {
  if (process.env.HIVEFLOW_BINARY) return process.env.HIVEFLOW_BINARY;
  try {
    return require.resolve(`${pkg}/bin/${exe}`);
  } catch (_) {
    return null;
  }
}

const bin = findBinary();
const env = Object.assign({}, process.env);
let cmd;
let args;
if (bin) {
  // The binary reads its resources (skills, bash modules of the swarm bridge) from
  // this package, so every install layout (nested or hoisted) behaves the same.
  if (!env.HIVEFLOW_ROOT) env.HIVEFLOW_ROOT = root;
  cmd = bin;
  args = process.argv.slice(2);
} else {
  cmd = 'bash';
  args = [path.join(root, 'hiveflow.sh')].concat(process.argv.slice(2));
}

const child = spawn(cmd, args, { stdio: 'inherit', env });

// Ctrl-C / kill reach the child directly (same terminal); the launcher just waits
// for it instead of dying first and leaving the REPL orphaned.
for (const sig of ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT']) {
  try {
    process.on(sig, () => {
      if (sig !== 'SIGINT' && sig !== 'SIGQUIT') child.kill(sig);
    });
  } catch (_) {
    /* signal not supported on this platform */
  }
}

child.on('error', (err) => {
  if (!bin && err.code === 'ENOENT') {
    console.error(
      `hiveflow: there is no native binary for ${process.platform}-${process.arch} and bash was not found.\n` +
        '  Install bash (Windows: Git Bash or WSL) or use the installer:\n' +
        '    macOS / Linux:  curl -fsSL https://hiveflow.ai/install.sh | sh\n' +
        '    Windows:        irm https://hiveflow.ai/install.ps1 | iex'
    );
  } else {
    console.error(`hiveflow: could not run ${cmd}: ${err.message}`);
  }
  process.exit(1);
});

child.on('exit', (code, signal) => {
  if (signal) {
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code === null ? 1 : code);
});
