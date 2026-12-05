'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { execFile } = require('node:child_process');
const { promisify } = require('node:util');
const { createRustClient, isCandidateProfile } = require('./rust-trial-data.cjs');

const run = promisify(execFile);
const queries = new Set(['snapshot', 'read', 'record', 'books', 'books-full', 'search', 'ocr-page', 'ocr-text', 'ocr-scan', 'book-match']);
const writerOperations = new Set(['revision', 'metrics', 'checkpoint', 'draft-get', 'draft-read', 'draft-set', 'draft-write', 'draft-recoveries']);
const writes = new Set(['records', 'ocr', 'progress', 'write', 'restore-envelope', 'desktop-restore', 'draft-set', 'draft-write']);

function createDesktopData(file) {
  const profile = fs.realpathSync(path.dirname(file));
  if (!isCandidateProfile(profile)) throw Error('不能在正式资料目录启动试用版 Rust 后台。');
  const binary = path.join(process.resourcesPath, 'rust-core', 'wenjian-rust-trial');
  let native;
  let reader;
  const ready = (async () => {
    if (!fs.existsSync(`${file}.sqlite3`)) {
      if (fs.existsSync(path.join(profile, '.wenjian-storage.json'))) {
        throw Error('找不到现有试用资料库，已停止打开，保留原资料。');
      }
      await run(binary, ['--initialize-test-profile', profile], { timeout: 30_000 });
    }
    native = createRustClient({ binary, profile, writerTest: true });
    await native.call('revision');
    if (!(await native.call('test-normalize-status')).normalized) {
      const revision = await native.call('revision');
      await native.call('test-normalize-commit', {
        expectedVersion: revision.version,
        testAt: new Date().toISOString(),
        mutationId: `normalize_${crypto.randomUUID()}`,
      });
    }
  })().catch(error => {
    native?.terminateForTest();
    throw error;
  });

  let closing;
  let acknowledgedWrites = Promise.resolve();
  function searchClient() {
    if (!reader || reader.failed) reader = createRustClient({ binary, profile, readOnly: true });
    return reader;
  }
  async function write(type, input) {
      if (writerOperations.has(type)) return native.call(type, input);
      const time = { testAt: new Date().toISOString(), testMutationId: crypto.randomUUID() };
      switch (type) {
        case 'records': {
          const { mutationId, changes, responseProtocol } = input;
          return native.call('patch', { mutationId, changes, responseProtocol, testAt: time.testAt });
        }
        case 'ocr':
          return native.call(type, { version: input.version, entry: input.entry, ...time });
        case 'progress':
          return native.call(type, { version: input.version, items: input.items, ...time });
        case 'write':
          return native.call('desktop-write', { value: input.value, ...time });
        case 'export':
          return native.call('test-export-snapshot');
        case 'restore-envelope':
          return native.call('test-restore-snapshot', { notebook: input.envelope, drafts: input.drafts || {}, testAt: time.testAt });
        case 'desktop-restore':
          return native.call('desktop-restore', { stageName: input.stageName });
        case 'zotero-input': {
          const { data } = await searchClient().call('snapshot');
          return { enabled: data.setupCompleted !== false && data.zoteroEnabled !== false, books: data.libraryBooks };
        }
        default:
          throw Error(`不支持的本地资料操作：${type}`);
      }
  }
  const notebook = {
    async call(type, input = {}) {
      if (closing) throw Error('资料库正在退出。');
      if (writes.has(type)) {
        const result = ready.then(() => write(type, input));
        // A reader started later sees every preceding commit, but does not
        // keep the writer waiting while SQLite serves its own read snapshot.
        acknowledgedWrites = Promise.allSettled([acknowledgedWrites, result]).then(() => {});
        return result;
      }
      await Promise.all([ready, acknowledgedWrites]);
      if (queries.has(type)) return searchClient().call(type, input);
      return write(type, input);
    },
    close() {
      if (!closing) closing = Promise.all([ready, acknowledgedWrites]).then(async () => {
        await Promise.allSettled([reader?.close(), native.close()]);
      });
      return closing;
    },
  };
  return {
    notebook,
    drafts: {
      call: (type, input) => notebook.call(type === 'read' ? 'draft-read' : type === 'write' ? 'draft-write' : type, input),
      close: async () => {},
    },
    get timings() { return native?.timings || []; },
  };
}

module.exports = { createDesktopData };
