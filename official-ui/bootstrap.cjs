'use strict';

const { app } = require('electron');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const requestedTestRoot = process.env.WENJIAN_IDENTICAL_TEST_ROOT;
const test = Boolean(requestedTestRoot);
let root;
if (test) {
  const temporary = fs.realpathSync(os.tmpdir());
  root = fs.realpathSync(requestedTestRoot);
  if (path.dirname(root) !== temporary || !path.basename(root).startsWith('wenjian-identical-')) {
    throw Error('界面对照测试需要使用独立的临时资料目录。');
  }
} else {
  const appData = fs.realpathSync(app.getPath('appData'));
  root = path.join(appData, 'WenjianRustSameInterface');
  fs.mkdirSync(root, { mode: 0o700, recursive: true });
  if (fs.realpathSync(root) !== root) throw Error('试用版资料目录不能是符号链接。');
}

const profile = path.join(root, '本机试用资料');
fs.mkdirSync(profile, { mode: 0o700, recursive: true });
if (fs.realpathSync(profile) !== profile) throw Error('试用版资料目录不能是符号链接。');

const marker = path.join(profile, '.wenjian-rust-candidate.json');
if (fs.existsSync(marker)) {
  const info = fs.lstatSync(marker);
  if (!info.isFile() || info.isSymbolicLink()) throw Error('无法验证试用版资料目录。');
  const label = JSON.parse(fs.readFileSync(marker, 'utf8'));
  if (label.engine !== 'isolated-rust-candidate' || label.schema !== 1) throw Error('无法验证试用版资料目录。');
} else {
  if (fs.readdirSync(profile).length) throw Error('此目录已有其他资料，试用版已停止启动。');
  fs.writeFileSync(marker, JSON.stringify({ engine: 'isolated-rust-candidate', schema: 1 }), { flag: 'wx', mode: 0o600 });
}

const trialMarker = path.join(profile, '.wenjian-rust-trial.json');
if (!fs.existsSync(trialMarker)) {
  fs.writeFileSync(trialMarker, JSON.stringify({ engine: 'wenjian-rust-trial', schema: 1 }), { flag: 'wx', mode: 0o600 });
}
for (const name of ['.wenjian-rust-trial.json', 'notebook.json', 'drafts.json', 'notebook.json.sqlite3', 'notebook.json.sqlite3-wal', 'notebook.json.sqlite3-shm', 'library', 'session']) {
  const stat = fs.lstatSync(path.join(profile, name), { throwIfNoEntry: false });
  if (stat?.isSymbolicLink()) throw Error('试用版资料不能通过符号链接访问。');
}

process.env.WENJIAN_TEST_DATA_DIR = profile;
process.env.WENJIAN_TEST_DISABLE_EXTERNAL = '1';
process.env.WENJIAN_RUST_CANDIDATE = '1';
process.env.WENJIAN_RUST_CANDIDATE_ROOT = root;
if (test) process.env.WENJIAN_TEST_HEADLESS = '1';
else {
  delete process.env.WENJIAN_TEST_HEADLESS;
  delete process.env.WENJIAN_TEST_IMPORT_PATH;
}
delete process.env.WENJIAN_OBSIDIAN_TEST_AUTOPAIR;
delete process.env.WENJIAN_TEST_RUST_JOURNALS;
app.setPath('userData', profile);
app.setPath('sessionData', path.join(profile, 'session'));
require('./main.js');
