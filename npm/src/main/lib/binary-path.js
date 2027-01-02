'use strict';

// Resolves the recorder binary that belongs to the machine this is running on.
//
// The binary is not downloaded and nothing is compiled at install time. Each
// supported platform has its own package carrying one prebuilt binary, declared
// here as an optional dependency, so a package manager installs the single
// package whose `os` and `cpu` fields match and ignores the rest.

const path = require('node:path');
const fs = require('node:fs');

const VERSION = require('../package.json').version;

const PACKAGES = {
  'linux-x64': '@provaneo/recorder-linux-x64',
  'linux-arm64': '@provaneo/recorder-linux-arm64',
  'win32-x64': '@provaneo/recorder-win32-x64',
  'win32-arm64': '@provaneo/recorder-win32-arm64',
};

const REPO = 'https://github.com/provaneo/provaneo-recorder';
const RELEASES = `${REPO}/releases`;

function executableName() {
  return process.platform === 'win32' ? 'provaneo-recorder.exe' : 'provaneo-recorder';
}

function platformKey() {
  return `${process.platform}-${process.arch}`;
}

// Returns { path } when the binary is on disk, or { message } explaining what is
// missing and what the reader can do about it.
function resolveBinary() {
  const key = platformKey();
  const packageName = PACKAGES[key];

  if (!packageName) {
    return { message: unsupportedPlatformMessage(key) };
  }

  let packageJsonPath;
  try {
    packageJsonPath = require.resolve(`${packageName}/package.json`);
  } catch {
    return { message: missingPackageMessage(packageName) };
  }

  const binary = path.join(path.dirname(packageJsonPath), 'bin', executableName());
  if (!fs.existsSync(binary)) {
    return { message: missingBinaryMessage(packageName, binary) };
  }

  return { path: binary };
}

function unsupportedPlatformMessage(key) {
  const built = 'Linux x64, Linux arm64, Windows x64 and Windows arm64.';

  if (process.platform === 'darwin') {
    // Deliberately does NOT point at the last release carrying macOS archives. That
    // release is several versions back and predates behaviour the current documentation
    // describes in the present tense, so a reader sent there gets a program that
    // disagrees with the instructions beside it. Building from source is the honest
    // route until a macOS build is published again.
    return [
      `provaneo-recorder ${VERSION} has no macOS build.`,
      '',
      `Version ${VERSION} publishes ${built}`,
      '',
      'On macOS, build it from source. The record format lives in its own repository',
      'and is a path dependency, so both are cloned side by side:',
      '',
      '  git clone https://github.com/provaneo/provaneo-receipt',
      `  git clone ${REPO}`,
      '  cd provaneo-recorder && cargo build --release',
      '',
      'Section 3 of INSTALL.md has it in full:',
      `  ${REPO}/blob/main/INSTALL.md`,
      '',
    ].join('\n');
  }

  return [
    `provaneo-recorder ${VERSION} has no build for ${key}.`,
    '',
    `Version ${VERSION} publishes ${built}`,
    `Source and release archives: ${RELEASES}`,
    '',
  ].join('\n');
}

function missingPackageMessage(packageName) {
  return [
    `The binary for this machine is missing: ${packageName} is not installed.`,
    '',
    'It is an optional dependency of provaneo-recorder, so an install that skips',
    'optional dependencies leaves nothing to run. Either install it directly:',
    `  npm install ${packageName}@${VERSION}`,
    'or reinstall provaneo-recorder without --omit=optional or --no-optional.',
    '',
  ].join('\n');
}

function missingBinaryMessage(packageName, binary) {
  return [
    `${packageName} is installed but its binary is not where it should be.`,
    '',
    `Looked for: ${binary}`,
    '',
    'This happens when node_modules is copied between machines of different',
    'kinds, since each binary is built for one of them. Reinstall on this machine.',
    '',
  ].join('\n');
}

module.exports = { resolveBinary, executableName, platformKey, PACKAGES, VERSION };
