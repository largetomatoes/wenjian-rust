'use strict';

const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');

const { chromium } = require(process.env.PLAYWRIGHT_MODULE || path.join(
  os.homedir(), '.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright',
));
const project = path.dirname(__dirname);
const baselineApp = process.argv[2] || '/Applications/问间.app';
const candidateApp = path.join(project, '交付/问间·同界面试用.app');
const book = path.join(project, 'tests/fixtures/reading.pdf');
const core = '阅读如何改变判断？';
const question = '经验变化的条件';
const otherQuestion = '语言和经验的关系';
const crossing = '语言作用于判断的时刻';
const noteTitle = '读书记下的判断';
const noteBody = '把第一页留下的判断与后面遇到的问题联系起来。';
const secondNote = '另一个独立的想法';

async function start(app, profile, candidate, { importPath = book } = {}) {
  await fs.mkdir(profile, { recursive: true });
  const executable = path.join(app, 'Contents/MacOS/问间');
  const child = spawn(executable, [
    '--remote-debugging-address=127.0.0.1', '--remote-debugging-port=0',
    `--user-data-dir=${candidate ? path.join(profile, '本机试用资料') : profile}`,
  ], { env: {
    ...process.env,
    WENJIAN_TEST_DATA_DIR: profile,
    WENJIAN_TEST_HEADLESS: '1',
    WENJIAN_TEST_DISABLE_EXTERNAL: '1',
    WENJIAN_TEST_IMPORT_PATH: importPath,
    ...(candidate ? { WENJIAN_IDENTICAL_TEST_ROOT: profile } : {}),
  }, stdio: ['ignore', 'pipe', 'pipe'] });
  let logs = '';
  try {
    const url = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(Error(`Desktop startup timed out. ${logs}`)), 20_000);
      const collect = chunk => {
        logs = (logs + chunk.toString()).slice(-16_000);
        const debug = logs.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/\S+)/);
        if (debug && logs.includes('WENJIAN_LOCAL_PORT=')) { clearTimeout(timer); resolve(debug[1]); }
      };
      child.stdout.on('data', collect);
      child.stderr.on('data', collect);
      child.once('error', error => { clearTimeout(timer); reject(error); });
      child.once('exit', code => { clearTimeout(timer); reject(Error(`App exited ${code}. ${logs}`)); });
    });
    const browser = await chromium.connectOverCDP(url);
    const context = browser.contexts()[0];
    const page = context.pages()[0] || await context.waitForEvent('page');
    page.setDefaultTimeout(8000);
    page.on('response', async response => {
      const route = new URL(response.url()).pathname;
      if (response.status() >= 400 && /^\/api\/(architecture|drafts|library|notebook)/.test(route)) {
        logs += `\n${response.status()} ${route}: ${(await response.text().catch(() => '')).slice(0, 280)}`;
      }
    });
    return {
      page,
      logs: () => logs,
      async crash() {
        if (child.exitCode !== null || child.signalCode !== null) return;
        const finished = new Promise(resolve => child.once('exit', resolve));
        child.kill('SIGKILL');
        await finished;
      },
      async close() {
        if (child.exitCode !== null || child.signalCode !== null) return;
        const finished = new Promise(resolve => child.once('exit', resolve));
        const timer = setTimeout(() => child.kill('SIGTERM'), 3000);
        try { const devtools = await context.newCDPSession(page); await devtools.send('Browser.close').catch(() => {}); await finished; }
        finally { clearTimeout(timer); }
      },
    };
  } catch (error) {
    child.kill('SIGTERM');
    throw error;
  }
}

async function canonicalView(locator) {
  return (await locator.ariaSnapshot()).split('\n')
    .filter(line => !/status|button "打开同步菜单|最近保存|修改时间|作者未填写 · 第/.test(line))
    .map(line => line.replace(/\d{4}\/\d{1,2}\/\d{1,2} \d{1,2}:\d{2}(?::\d{2})?/g, '[时间]'))
    .join('\n');
}

async function waitForNote(page, title, body) {
  await page.waitForFunction(async ({ title, body }) => {
    const response = await fetch('/api/notebook');
    if (!response.ok) return false;
    const notebook = await response.json();
    return notebook.data?.bookThoughts.some(note => note.composition?.title === title && note.text.includes(body));
  }, { title, body }, { timeout: 12_000, polling: 250 });
}

async function exercise(page) {
  const ui = {};
  const first = page.getByRole('dialog', { name: '一封给使用者的信', exact: true });
  await first.waitFor();
  ui.letter = await canonicalView(first);
  await first.getByRole('button', { name: '进入问间' }).click();
  await page.getByRole('button', { name: '先开始使用' }).click();
  await page.getByRole('textbox', { name: '核心问题' }).fill(core);
  await page.getByRole('button', { name: '开始记录' }).click();
  const graph = page.getByRole('group', { name: '全部问题与联系' });
  await graph.getByRole('button', { name: `核心问题：${core}` }).waitFor();
  ui.graph = await canonicalView(graph);
  await page.getByRole('button', { name: '添加一级问题' }).click();
  const create = page.getByRole('dialog', { name: '添加一个子问题' });
  await create.getByRole('textbox', { name: '子问题', exact: true }).fill(question);
  await create.getByRole('textbox', { name: '展开记录（可选）' }).fill('原始判断。');
  await create.getByRole('button', { name: '保留下来' }).click();
  const detail = page.getByRole('dialog', { name: question, exact: true });
  await detail.getByText('原始判断。', { exact: true }).waitFor();
  ui.question = await canonicalView(detail);
  await detail.getByRole('button', { name: '关闭', exact: true }).click();
  await detail.waitFor({ state: 'hidden' });
  await page.getByRole('button', { name: '添加一级问题' }).click();
  await create.getByRole('textbox', { name: '子问题', exact: true }).fill(otherQuestion);
  await create.getByRole('button', { name: '保留下来' }).click();
  const other = page.getByRole('dialog', { name: otherQuestion, exact: true });
  await other.getByRole('button', { name: '关闭', exact: true }).click();
  await other.waitFor({ state: 'hidden' });
  await page.getByRole('button', { name: '交叉思考', exact: true }).click();
  const picker = page.getByRole('dialog', { name: '选择关联板块' });
  await picker.getByRole('button', { name: /^展开 主问题/ }).click();
  await picker.getByRole('checkbox', { name: new RegExp(question) }).check();
  await picker.getByRole('checkbox', { name: new RegExp(otherQuestion) }).check();
  await picker.getByRole('textbox', { name: '交叉思考标题' }).fill(crossing);
  await picker.getByRole('button', { name: '进入笔记' }).click();
  const intersection = page.getByRole('dialog', { name: crossing, exact: true });
  await intersection.getByRole('heading', { name: crossing }).waitFor();
  ui.intersection = await canonicalView(intersection);
  await intersection.getByRole('button', { name: '关闭', exact: true }).click();
  await intersection.waitFor({ state: 'hidden' });
  await page.getByRole('button', { name: /^卡片集 0/ }).click();
  const cards = page.getByRole('complementary', { name: '卡片集' });
  await cards.getByRole('textbox', { name: '记下一个想法' }).fill('还没决定放到哪里的一张卡片。');
  await cards.getByRole('button', { name: '添加卡片' }).click();
  await cards.getByRole('button', { name: /还没决定放到哪里的一张卡片/ }).waitFor();
  ui.cards = await canonicalView(cards);
  await cards.getByRole('button', { name: '收起卡片集' }).click();
  await page.getByRole('button', { name: '书库', exact: true }).click();
  const chooser = page.getByRole('dialog', { name: '选择书库' });
  ui.bookshelf = await canonicalView(chooser);
  await chooser.getByRole('button', { name: '读书', exact: true }).click();
  const reader = page.getByRole('dialog', { name: '读书', exact: true });
  await reader.getByRole('button', { name: '导入书籍' }).first().click();
  await reader.getByRole('button', { name: '写笔记' }).click();
  const board = reader.getByRole('complementary', { name: '查找笔记' });
  await board.getByRole('textbox', { name: '笔记标题' }).fill(noteTitle);
  await board.getByRole('textbox', { name: '笔记正文' }).fill(noteBody);
  const saved = board.getByRole('status').filter({ hasText: /已保存/ }).first();
  await saved.waitFor();
  await waitForNote(page, noteTitle, noteBody);
  const line = reader.locator('.textLayer span').filter({ hasText: 'A thought starts with a question.' }).first();
  await line.waitFor();
  const cite = board.getByRole('button', { name: '引用选文' });
  for (let attempt = 0; attempt < 3 && !await cite.isEnabled(); attempt++) {
    await line.scrollIntoViewIfNeeded();
    const box = await line.boundingBox();
    const y = box.y + box.height / 2;
    await page.mouse.move(box.x + 1, y);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width - 1, y, { steps: 16 });
    await page.mouse.up();
  }
  await cite.click();
  await board.getByRole('button', { name: /^引用 1：/ }).waitFor();
  await saved.waitFor();
  ui.reader = await canonicalView(board.getByRole('toolbar', { name: '笔记工具' }));
  await board.getByRole('button', { name: /新建笔记/ }).click();
  await board.getByRole('button', { name: /^引用 1：/ }).waitFor({ state: 'hidden' });
  await board.getByRole('status').filter({ hasText: /尚未修改/ }).waitFor({ timeout: 3000 }).catch(() => {});
  const titleInput = board.getByRole('textbox', { name: '笔记标题' });
  assert.equal(await titleInput.inputValue(), '');
  await titleInput.fill(secondNote);
  const secondBody = '这篇没有引用，也要独立保留。';
  await board.getByRole('textbox', { name: '笔记正文' }).fill(secondBody);
  await saved.waitFor();
  await waitForNote(page, secondNote, secondBody);
  await reader.getByRole('button', { name: '退出阅读' }).click();
  await reader.waitFor({ state: 'hidden' });
  await page.getByRole('button', { name: '文稿', exact: true }).click();
  const writing = page.getByRole('dialog', { name: '文稿' });
  for (const title of [noteTitle, secondNote]) {
    await writing.getByRole('button', { name: new RegExp(title) }).first().waitFor();
  }
  ui.writing = await canonicalView(writing.getByRole('navigation', { name: '笔记与文稿' }));
  return ui;
}

async function run() {
  const temporary = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'wenjian-identical-'));
  const aligned = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'wenjian-identical-'));
  let baseline;
  let candidate;
  try {
    baseline = await start(baselineApp, temporary, false);
    const gold = await exercise(baseline.page);
    await baseline.close();
    candidate = await start(candidateApp, aligned, true);
    const actual = await exercise(candidate.page);
    assert.deepEqual(actual, gold);
    console.log(`Equivalent controls in ${Object.keys(gold).join(', ')}`);
    await candidate.close();

    const database = new DatabaseSync(path.join(aligned, '本机试用资料/notebook.json.sqlite3'), { readOnly: true });
    try {
      assert.equal(database.prepare("SELECT json FROM meta WHERE key='rustNativeFixtureInit'").get().json, 'true');
      const states = database.prepare("SELECT r.collection,b.json FROM records r JOIN blobs b ON r.hash=b.hash WHERE r.collection IN ('notes','bookThoughts','cards','crossThoughts')").all();
      for (const content of [core, question, otherQuestion, crossing, noteTitle, noteBody, secondNote, '还没决定放到哪里的一张卡片。']) {
        assert.ok(states.some(value => value.json.includes(content)), `Rust SQLite is missing ${content}`);
      }
      const papers = states.filter(row => row.collection === 'bookThoughts');
      assert.equal(papers.length, 2);
      assert.ok(papers.some(row => row.json.includes(noteTitle) && row.json.includes(noteBody)));
      assert.ok(papers.some(row => row.json.includes(secondNote) && row.json.includes('这篇没有引用，也要独立保留。')));
    } finally { database.close(); }

    candidate = await start(candidateApp, aligned, true);
    await candidate.page.getByRole('group', { name: '全部问题与联系' }).getByRole('button', { name: `核心问题：${core}` }).waitFor();
    await candidate.page.getByRole('button', { name: '文稿', exact: true }).click();
    await candidate.page.getByRole('dialog', { name: '文稿' }).getByRole('button', { name: new RegExp(noteTitle) }).first().click();
    await candidate.page.waitForFunction(body => document.querySelector('textarea[aria-label="笔记正文"]')?.value.includes(body), noteBody, { timeout: 8000 });
    console.log('Rust saved the graph, cross-links, card and two independent PDF notes and reopened the selected note after restart.');
  } catch (error) {
    console.error(baseline?.logs());
    console.error(candidate?.logs());
    throw error;
  } finally {
    await Promise.allSettled([baseline?.close(), candidate?.close()]);
    await fs.rm(temporary, { recursive: true, force: true });
    await fs.rm(aligned, { recursive: true, force: true });
  }
}

if (require.main === module) run().then(() => process.exit(0), error => { console.error(error); process.exit(1); });
module.exports = { start, candidateApp };
