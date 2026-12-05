'use strict';

const { execFile } = require('node:child_process');
const { randomUUID } = require('node:crypto');
const fs = require('node:fs/promises');
const path = require('node:path');
const { promisify } = require('node:util');

const run = promisify(execFile);

function createDesktopBackup(profile) {
  const binary = path.join(process.resourcesPath, 'rust-core', 'wenjian-rust-trial');
  const root = path.join(profile, 'stream-restore-fixtures');
  async function rust(args) {
    try {
      const { stdout } = await run(binary, args, { maxBuffer: 64 * 1024 });
      return JSON.parse(stdout);
    } catch (error) {
      if (error.stderr?.trim()) throw Error(error.stderr.trim().replace(/^Rust trial core stopped:\s*/, ''));
      throw error;
    }
  }
  const cleanup = name => fs.rm(path.join(root, name), { recursive: true, force: true });
  return {
    export(destination) {
      return rust(['--desktop-export', profile, destination, new Date().toISOString()]);
    },
    async prepare(source) {
      await fs.mkdir(root, { mode: 0o700, recursive: true });
      if (await fs.realpath(root) !== root) throw Error('恢复暂存目录无效。');
      const name = randomUUID();
      try {
        const summary = await rust(['--desktop-prepare-restore', profile, source, name]);
        return { name, ...summary };
      } catch (error) {
        await cleanup(name);
        throw error;
      }
    },
    cleanup,
  };
}

module.exports = { createDesktopBackup };
