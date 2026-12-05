import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { buildRenderer } from './renderer.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const project = path.dirname(here);
const trial = path.resolve(project, '../问间Rust试验');
const officialSource = process.env.WENJIAN_OFFICIAL_SOURCE || path.resolve(project, '../问间Obsidian联动架构/implementation/wenjian-source');
const rustSource = path.join(trial, 'source/rust-core');
const baseline = process.argv[2] || '/Applications/问间.app';
const name = '问间·同界面试用.app';
const output = path.join(project, '交付', name);
const installedContents = path.join(baseline, 'Contents');
const installedResources = path.join(installedContents, 'Resources');
const asarModule = process.env.WENJIAN_ASAR_MODULE || path.join(
  os.homedir(), 'Documents/Codex/2026-10-13/x20-apk-wenjian-2-4-2/work/wenjian/work/mac-app/node_modules/@electron/asar/lib/asar.js',
);
const asar = await import(pathToFileURL(asarModule));

function replaceOnce(source, before, after) {
  const pieces = source.split(before);
  if (pieces.length !== 2) throw Error(`正式版载入逻辑已改变，停止打包。片段为 ${before.slice(0, 72)}`);
  return pieces[0] + after + pieces[1];
}

execFileSync('cargo', ['build', '--locked', '--release', '--offline'], {
  cwd: rustSource,
  env: { ...process.env, CARGO_HOME: process.env.CARGO_HOME || path.join(trial, 'tools/cargo'), MACOSX_DEPLOYMENT_TARGET: '13.0' },
  stdio: 'inherit',
});
execFileSync('cargo', ['build', '--locked', '--release', '--offline'], {
  cwd: project,
  env: { ...process.env, CARGO_HOME: process.env.CARGO_HOME || path.join(trial, 'tools/cargo'), MACOSX_DEPLOYMENT_TARGET: '13.0' },
  stdio: 'inherit',
});
await fs.mkdir(path.dirname(output), { recursive: true });
const work = await fs.mkdtemp(path.join(path.dirname(output), '.same-interface-'));
const bundle = path.join(work, name);
try {
  execFileSync('/usr/bin/ditto', [baseline, bundle]);
  const contents = path.join(bundle, 'Contents');
  const resources = path.join(contents, 'Resources');
  const archive = path.join(resources, 'app.asar');
  const source = path.join(work, 'source');
  asar.extractAll(path.join(installedResources, 'app.asar'), source);

  const pkgPath = path.join(source, 'package.json');
  const pkg = JSON.parse(await fs.readFile(pkgPath, 'utf8'));
  if (pkg.main !== 'main.js' || pkg.recordStorage !== true) throw Error('当前正式安装包无法直接接入本地 Rust 资料库。');
  Object.assign(pkg, { main: 'same-interface-bootstrap.cjs', architectureTrial: true, previewName: '问间' });
  await fs.writeFile(pkgPath, JSON.stringify(pkg, null, 2));
  await fs.copyFile(path.join(here, 'bootstrap.cjs'), path.join(source, pkg.main));
  await fs.copyFile(path.join(here, 'desktop-data.cjs'), path.join(source, 'desktop-data.cjs'));
  await fs.copyFile(path.join(here, 'desktop-backup.cjs'), path.join(source, 'desktop-backup.cjs'));
  await fs.copyFile(path.join(trial, 'source/work/mac-app/asar-src/rust-trial-data.cjs'), path.join(source, 'rust-trial-data.cjs'));
  await fs.copyFile(path.join(trial, 'source/work/mac-app/asar-src/rust-vision-ocr.cjs'), path.join(source, 'rust-vision-ocr.cjs'));

  const mainPath = path.join(source, 'main.js');
  let main = await fs.readFile(mainPath, 'utf8');
  if (main !== await fs.readFile(path.join(officialSource, 'work/mac-app/asar-src/main.js'), 'utf8')) {
    throw Error('正式安装包和行为修改所用的界面源码版本不同。');
  }
  main = replaceOnce(main,
    "architectureData=require('./architecture-data.cjs').createArchitectureData(dataPath,draftsPath);",
    "architectureData=require('./desktop-data.cjs').createDesktopData(dataPath);");
  // Zotero is a local application, and the normal opt-in stays in the same UI.
  main = replaceOnce(main,
    "||url.pathname.startsWith('/api/zotero/')||url.pathname==='/api/app/update'",
    "||headlessFixture&&url.pathname.startsWith('/api/zotero/')||url.pathname==='/api/app/update'");
  main = replaceOnce(main,
    "app.on('will-quit',()=>{",
    "app.on('will-quit',()=>{void architectureData?.notebook.close().catch(console.error);");
  main = replaceOnce(main,
    "async function exportCompleteBackup(options){await checkpointLocalData();if(architectureData)await windowsData.call('export');return exportCompleteBackupFile(options);}",
    `const backupService=()=>require('./desktop-backup.cjs').createDesktopBackup(app.getPath('userData'));
async function exportCompleteBackup(options){await draftQueue;await checkpointLocalData();return backupService().export(options.destination);}
async function protectOpenEditors(){if(mainWindow&&!mainWindow.isDestroyed()&&await mainWindow.webContents.executeJavaScript('window.__wenjianPrepareClose ? window.__wenjianPrepareClose() : Promise.resolve(true)')===false)throw Error('请先保存当前草稿，再执行备份操作。');}`);
  main = replaceOnce(main,
    "    const summary = await exportCompleteBackup({ notebookPath: dataPath, libraryDir, draftsPath, destination: result.filePath,",
    "    await protectOpenEditors();\n    const summary = await exportCompleteBackup({ notebookPath: dataPath, libraryDir, draftsPath, destination: result.filePath,");
  main = replaceOnce(main, '  if (chosen.canceled || !chosen.filePaths[0]) return;\n  try {\n    const source = chosen.filePaths[0];',
    '  if (chosen.canceled || !chosen.filePaths[0]) return;\n  let staged;\n  try {\n    const source = chosen.filePaths[0];');
  main = replaceOnce(main,
    'summary = await inspectCompleteBackup(source, (candidate) => Number.isInteger(candidate?.version) && validNotebookData(candidate?.data));',
    'summary = staged = await backupService().prepare(source);');
  main = replaceOnce(main, '${summary.entries.length} 本书，所有文件已经校验。', '${summary.books} 本书，所有文件已经校验。');
  main = replaceOnce(main,
    '    if (confirmation.response !== 1) return;\n    restoringBackup = true;',
    '    if (confirmation.response !== 1) return;\n    await protectOpenEditors();\n    restoringBackup = true;');
  main = replaceOnce(main,
    "      await restoreCompleteBackup({ archivePath: source, notebookPath: dataPath, libraryDir, draftsPath, validateNotebook: (candidate) => Number.isInteger(candidate?.version) && validNotebookData(candidate?.data), writeNotebook: (candidate) => writeStore({...candidate,localTrash:candidate.localTrash||[]}), writeDrafts });\n    }\n    else await writeStore({...value,localTrash:value.localTrash||[]});",
    "      await windowsData.call('desktop-restore',{stageName:staged.name});\n    }\n    else await windowsData.call('restore-envelope',{envelope:{...value,localTrash:value.localTrash||[]},drafts:await readDrafts()});");
  main = replaceOnce(main, '  } finally { restoringBackup = false; }\n}\n\nfunction setMenu()',
    '  } finally { if(staged)await backupService().cleanup(staged.name).catch(console.error);restoringBackup = false; }\n}\n\nfunction setMenu()');
  main = replaceOnce(main, "      if(url.pathname.startsWith('/api/architecture/')){",
    `      if(url.pathname.startsWith('/api/architecture/')){
        if(url.pathname==='/api/architecture/vision-ocr'){
          visionOcr??=require('./rust-vision-ocr.cjs').createVisionOcr({binary:path.join(process.resourcesPath,'rust-core','wenjian-native-ocr'),timeout:30000,watchParent:true});
          return visionOcr(request,response);
        }
        if(headlessFixture&&process.env.WENJIAN_IDENTICAL_TEST_ROOT&&url.pathname==='/api/architecture/fixture-backup'&&request.method==='POST'){
          void (async()=>{let staged;try{
            const {action}=await requestBody(request,1024);
            const destination=path.join(process.env.WENJIAN_IDENTICAL_TEST_ROOT,'roundtrip.wenjian-backup');
            if(action==='export')return jsonReply(response,200,await exportCompleteBackup({destination}));
            if(action==='restore'){
              staged=await backupService().prepare(destination);
              return jsonReply(response,200,await serializeNotebook(()=>windowsData.call('desktop-restore',{stageName:staged.name})));
            }
            return jsonReply(response,400,{error:'未知的测试备份操作。'});
          }catch(error){return jsonReply(response,400,{error:error.message});}finally{if(staged)await backupService().cleanup(staged.name);}})();return;
        }
        if(request.method==='POST'&&(url.pathname==='/api/architecture/book-match'||url.pathname==='/api/architecture/ocr-scan')){
          const match=url.pathname.endsWith('book-match');
          void (async()=>{try{return jsonReply(response,200,await windowsData.call(match?'book-match':'ocr-scan',await requestBody(request,match?32*1024*1024:8192)));}catch(error){return jsonReply(response,error.status||500,{error:error.message});}})();return;
        }`);
  main = replaceOnce(main, 'let architectureData=null;', 'let architectureData=null,visionOcr;');
  await fs.writeFile(mainPath, main);
  await buildRenderer({ baseline: officialSource, trial, stage: path.join(work, 'renderer'), staticDir: path.join(resources, 'static') });

  const core = path.join(resources, 'rust-core');
  await fs.mkdir(core, { recursive: true });
  const binary = path.join(core, 'wenjian-rust-trial');
  await fs.copyFile(path.join(rustSource, 'target/release/wenjian-rust-trial'), binary);
  await fs.chmod(binary, 0o755);
  const ocr = path.join(core, 'wenjian-native-ocr');
  await fs.copyFile(path.join(project, 'target/release/wenjian-local'), ocr);
  await fs.chmod(ocr, 0o755);
  execFileSync('/usr/bin/codesign', ['--force', '--sign', '-', binary]);
  execFileSync('/usr/bin/codesign', ['--force', '--sign', '-', ocr]);
  await asar.createPackage(source, archive);

  const plistPath = path.join(contents, 'Info.plist');
  const plist = JSON.parse(execFileSync('/usr/bin/plutil', ['-convert', 'json', '-o', '-', plistPath], { encoding: 'utf8' }));
  plist.CFBundleIdentifier = 'com.wenjian.rust.same-interface';
  plist.CFBundleDisplayName = '问间·同界面试用';
  plist.ElectronAsarIntegrity = { 'Resources/app.asar': { algorithm: 'SHA256', hash: crypto.createHash('sha256').update(asar.getRawHeader(archive).headerString).digest('hex') } };
  await fs.writeFile(plistPath, JSON.stringify(plist));
  execFileSync('/usr/bin/plutil', ['-convert', 'xml1', plistPath]);
  execFileSync('/usr/bin/codesign', ['--force', '--deep', '--sign', '-', bundle]);
  execFileSync('/usr/bin/codesign', ['--verify', '--deep', '--strict', bundle]);

  const previous = path.join(work, 'previous.app');
  const exists = await fs.lstat(output).catch(error => { if (error.code === 'ENOENT') return null; throw error; });
  if (exists) await fs.rename(output, previous);
  try { await fs.rename(bundle, output); }
  catch (error) { if (exists) await fs.rename(previous, output); throw error; }
  console.log(`${pkg.releaseVersion} (${pkg.buildVersion}) · ${output}`);
} finally {
  await fs.rm(work, { recursive: true, force: true });
}
