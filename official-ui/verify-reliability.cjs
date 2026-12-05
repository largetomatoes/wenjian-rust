'use strict';

const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { start, candidateApp } = require('./verify.cjs');

const sample = path.join(__dirname, '../../问间Rust试验/source/tests/fixtures/reading-board');
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const original = '等待保存时原来的文字仍属于第一篇。';
const interrupted = '第二篇已经写入草稿，但进程会马上异常结束。';

async function request(page, pathname, input) {
  return page.evaluate(async ({ pathname, input }) => {
    const response = await fetch(pathname, input === undefined ? {} : {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(input),
    });
    return { status: response.status, data: await response.json() };
  }, { pathname, input });
}

async function enter(page, initialized) {
  const initial = page.getByRole('button', { name: '进入问间', exact: true });
  const graph = page.getByRole('group', { name: '全部问题与联系' });
  await initial.or(graph).first().waitFor();
  if (await initial.isVisible()) {
    await initial.click();
    await page.getByRole('button', { name: '先开始使用' }).click();
  }
  if (!initialized) {
    await page.getByRole('textbox', { name: '核心问题' }).fill('测试备份回收');
    await page.getByRole('button', { name: '开始记录' }).click();
  }
  await graph.waitFor();
}

async function seed(root) {
  const profile = path.join(root, '本机试用资料');
  await fs.mkdir(profile);
  const notes = JSON.parse(await fs.readFile(path.join(sample, 'notebook.json'), 'utf8'));
  notes.data.setupCompleted = true;
  const savedEpub = notes.data.libraryBooks.find(book => book.format === 'epub');
  const epubBytes = await fs.readFile(path.join(sample, 'library', savedEpub.storedFile));
  savedEpub.cloudFile = {
    key: 'books/fixture.epub',
    sha256: hash(epubBytes),
    size: epubBytes.length,
  };
  notes.data.notes[0].revisions.push({
    title: '修订前的问题',
    nextTitle: notes.data.notes[0].title,
    body: '这段原文要随备份一起保留。',
    source: '',
    origin: '自己的思考',
    reason: '重新梳理书中引文',
    at: '2025-04-03T08:04:05.000Z',
  });
  await fs.writeFile(path.join(profile, 'notebook.json'), JSON.stringify(notes));
  await fs.cp(path.join(sample, 'library'), path.join(profile, 'library'), { recursive: true });
  await fs.writeFile(path.join(profile, '.wenjian-rust-candidate.json'), JSON.stringify({ engine: 'isolated-rust-candidate', schema: 1 }));
  await fs.writeFile(path.join(profile, '.wenjian-rust-trial.json'), JSON.stringify({ engine: 'wenjian-rust-trial', schema: 1 }));
  return { profile, notes };
}

async function bookPanel(page, bookTitle) {
  await page.getByRole('button', { name: '书库', exact: true }).click();
  await page.getByRole('dialog', { name: '选择书库' }).getByRole('button', { name: '读书', exact: true }).click();
  const reader = page.getByRole('dialog', { name: '读书', exact: true });
  await reader.getByRole('button', { name: new RegExp(bookTitle) }).first().click();
  return reader;
}

async function writingPane(reader) {
  await reader.getByRole('button', { name: '写笔记', exact: true }).click();
  return reader.getByRole('complementary', { name: '查找笔记' });
}

async function verifyScanReader(page) {
  await enter(page, false);
  await page.getByRole('button', { name: '书库', exact: true }).click();
  await page.getByRole('dialog', { name: '选择书库' }).getByRole('button', { name: '读书', exact: true }).click();
  const reader = page.getByRole('dialog', { name: '读书', exact: true });
  const recognized = page.waitForResponse(response => response.url().endsWith('/api/architecture/vision-ocr'), { timeout: 38_000 });
  await reader.getByRole('button', { name: '导入书籍' }).first().click();
  const response = await recognized;
  assert.equal(response.status(), 200, await response.text());
  const selection = reader.locator('.ocr-text-runs').first();
  await selection.waitFor();
  assert.match(await selection.textContent(), /Reading connects questions and ideas/i);
  const selected = await selection.evaluate(root => {
    const range = document.createRange();
    range.selectNodeContents(root);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    const text = selection.toString();
    selection.removeAllRanges();
    return text;
  });
  assert.match(selected, /Reading\s+connects\s+questions\s+and\s+ideas/i);
  await reader.getByRole('button', { name: '搜索本书' }).click();
  const query = reader.getByRole('textbox', { name: '在本书中搜索文字' });
  await query.fill('questions and ideas');
  const matched = page.waitForResponse(item => item.url().endsWith('/api/architecture/book-match') && item.ok());
  await query.press('Enter');
  await matched;
  await reader.getByRole('button', { name: /第 1 页.*questions and ideas/i }).click();
  await page.waitForFunction(() => CSS.highlights.has('wenjian-search'));
}

async function run() {
  const temp = await fs.realpath(os.tmpdir());
  const source = await fs.mkdtemp(path.join(temp, 'wenjian-identical-'));
  const target = await fs.mkdtemp(path.join(temp, 'wenjian-identical-'));
  const scanRoot = await fs.mkdtemp(path.join(temp, 'wenjian-identical-'));
  let live;
  let restored;
  let scanReader;
  try {
    const { profile, notes } = await seed(source);
    live = await start(candidateApp, source, true);
    await enter(live.page, true);
    const reader = await bookPanel(live.page, '阅读联动 PDF 样书');
    const board = await writingPane(reader);
    const title = board.getByRole('textbox', { name: '笔记标题' });
    const body = board.getByRole('textbox', { name: '笔记正文' });
    await title.fill('第一篇快速切换');
    await body.fill(original);

    const pattern = '**/api/drafts';
    let signalBlocked, release;
    const blocked = new Promise(resolve => { signalBlocked = resolve; });
    const waitForRelease = new Promise(resolve => { release = resolve; });
    const holdDraft = async route => {
      if (route.request().method() === 'PUT') { signalBlocked(); await waitForRelease; }
      await route.continue();
    };
    await live.page.route(pattern, holdDraft);
    try {
      await board.getByRole('button', { name: /新建笔记/ }).click();
      await Promise.race([blocked, new Promise((_, reject) => setTimeout(() => reject(Error('No outgoing draft to hold')), 5000))]);
      await live.page.locator('.composition-writing[inert]').waitFor();
      await live.page.keyboard.type('must not enter old note');
    } finally {
      release();
      await live.page.unrouteAll({ behavior: 'wait' });
    }
    await live.page.locator('.composition-writing:not([inert])').waitFor();
    assert.equal(await title.inputValue(), '');
    await title.fill('第二篇崩溃恢复');
    const acknowledged = live.page.waitForResponse(response => response.url().endsWith('/api/drafts')
      && response.request().method() === 'PUT' && response.request().postData()?.includes(interrupted) && response.ok());
    await body.fill(interrupted);
    await acknowledged;
    await live.crash();

    live = await start(candidateApp, source, true);
    await enter(live.page, true);
    const reopened = await bookPanel(live.page, '阅读联动 PDF 样书');
    const recovered = await writingPane(reopened);
    await live.page.waitForFunction(value => document.querySelector('textarea[aria-label="笔记正文"]')?.value === value, interrupted);
    const initial = await request(live.page, '/api/notebook');
    assert.ok(initial.data.data.bookThoughts.some(row => row.composition.title === '第一篇快速切换' && row.text.includes(original)));
    assert.equal(await recovered.getByRole('textbox', { name: '笔记标题' }).inputValue(), '第二篇崩溃恢复');
    console.log('Delayed note switch preserved the first note. The second draft survived SIGKILL and reopened under its own title.');

    const largeDrafts = ['large-backup-fixture-1', 'large-backup-fixture-2'];
    for (const key of largeDrafts) {
      const status = await live.page.evaluate(async key => {
        const response = await fetch('/api/drafts', {
          method: 'PUT', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ key, value: { text: 'x'.repeat(17 * 1024 * 1024) } }),
        });
        return response.status;
      }, key);
      assert.equal(status, 200, 'A large individual draft must be accepted.');
    }
    const archived = await request(live.page, '/api/architecture/fixture-backup', { action: 'export' });
    assert.equal(archived.status, 200, JSON.stringify(archived.data));
    assert.equal(archived.data.books, 2);
    const archive = await fs.readFile(path.join(source, 'roundtrip.wenjian-backup'));
    assert.ok(archive.subarray(0, 18).toString().startsWith('WENJIAN_BACKUP_V1'));

    restored = await start(candidateApp, target, true);
    await enter(restored.page, false);
    const targetProfile = path.join(target, '本机试用资料');
    const colliding = path.join(targetProfile, 'library/reading.pdf');
    await fs.writeFile(colliding, '保留碰撞文件');
    const archivePath = path.join(target, 'roundtrip.wenjian-backup');
    await fs.writeFile(archivePath, archive);
    const result = await request(restored.page, '/api/architecture/fixture-backup', { action: 'restore' });
    assert.equal(result.status, 200, JSON.stringify(result.data));
    assert.equal(result.data.books, 2);
    assert.ok(result.data.drafts > 0);
    const snapshot = await request(restored.page, '/api/notebook');
    assert.equal(snapshot.data.data.libraryHighlights.length, notes.data.libraryHighlights.length);
    assert.equal(snapshot.data.data.readingNotes.length, notes.data.readingNotes.length);
    assert.deepEqual(snapshot.data.data.notes[0].revisions, notes.data.notes[0].revisions);
    assert.ok(snapshot.data.data.bookThoughts.some(row => row.text.includes(original)));
    const drafts = await request(restored.page, '/api/drafts');
    assert.ok(JSON.stringify(drafts.data).includes(interrupted));
    for (const key of largeDrafts) {
      assert.equal(drafts.data.drafts[key].text.length, 17 * 1024 * 1024);
    }
    for (const entry of snapshot.data.data.libraryBooks) {
      const from = notes.data.libraryBooks.find(book => book.id === entry.id);
      assert.equal(hash(await fs.readFile(path.join(profile, 'library', from.storedFile))), hash(await fs.readFile(path.join(targetProfile, 'library', entry.storedFile))));
    }
    assert.equal(await fs.readFile(colliding, 'utf8'), '保留碰撞文件');
    const damaged = Buffer.from(archive);
    damaged[damaged.length - 1] ^= 255;
    await fs.writeFile(archivePath, damaged);
    const rejected = await request(restored.page, '/api/architecture/fixture-backup', { action: 'restore' });
    assert.equal(rejected.status, 400, JSON.stringify(rejected.data));
    assert.deepEqual((await request(restored.page, '/api/notebook')).data, snapshot.data);
    await restored.close();
    restored = await start(candidateApp, target, true);
    await enter(restored.page, true);
    const cloudRequests = [];
    restored.page.on('request', message => {
      if (new URL(message.url()).pathname === '/api/sync/book') cloudRequests.push(message);
    });
    const epub = await bookPanel(restored.page, '阅读联动 EPUB 样书');
    await epub.frameLocator('.epub-stage iframe').first().getByText('阅读让问题逐渐清楚，留下每次思考的过程。').waitFor();
    assert.equal(cloudRequests.length, 0);
    console.log('Rust restored byte-identical PDF/EPUB, history, annotations and over 32 MiB of drafts. File collisions, invalid archive rejection, and opening the restored EPUB were verified.');

    const scan = path.join(__dirname, '../tests/fixtures/scan.pdf');
    const image = path.join(target, 'scan-native');
    execFileSync('pdftoppm', ['-f', '1', '-l', '1', '-r', '146', '-gray', '-singlefile', scan, image]);
    const input = (await fs.readFile(image + '.pgm')).toString('base64');
    const native = await restored.page.evaluate(async base64 => {
      const bytes = Uint8Array.from(atob(base64), value => value.charCodeAt(0));
      const response = await fetch('/api/architecture/vision-ocr', {
        method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: bytes,
      });
      return { status: response.status, value: await response.json() };
    }, input);
    assert.equal(native.status, 200, JSON.stringify(native.value));
    assert.equal(native.value.engine, 'macOS Vision');
    const text = native.value.lines.map(line => line.text).join('\n');
    assert.match(text, /Reading connects questions and ideas/i);
    assert.match(text, /[\p{Script=Han}]{3}/u);
    assert.ok(native.value.lines.every(line => line.x1 > line.x0 && line.y1 > line.y0));
    console.log('Rust Vision recognized Chinese and spaced English from a real scanned PDF with normalized selectable coordinates.');
    scanReader = await start(candidateApp, scanRoot, true, { importPath: scan });
    await verifyScanReader(scanReader.page);
    console.log('Opening a scanned PDF automatically ran Rust OCR, built the text layer, and used Rust search to navigate to the hit.');
  } catch (error) {
    console.error(live?.logs(), restored?.logs(), scanReader?.logs());
    throw error;
  } finally {
    await Promise.allSettled([live?.close(), restored?.close(), scanReader?.close()]);
    await Promise.all([source, target, scanRoot].map(profile => fs.rm(profile, { recursive: true, force: true })));
  }
}

run().then(() => process.exit(0), error => { console.error(error); process.exit(1); });
