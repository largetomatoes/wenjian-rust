import fs from 'node:fs/promises';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

function replaceOnce(text, from, to) {
  const parts = text.split(from);
  if (parts.length !== 2) throw Error(`正式界面源码已经变化：${from.slice(0, 75)}`);
  return parts[0] + to + parts[1];
}

export async function buildRenderer({ baseline, trial, stage, staticDir }) {
  await fs.mkdir(stage, { recursive: true });
  for (const name of ['package.json', 'tsconfig.json', 'app', 'components', 'hooks', 'lib', 'public', 'assets', 'vendor', 'work/mac-app/local-spa']) {
    await fs.mkdir(path.dirname(path.join(stage, name)), { recursive: true });
    await fs.cp(path.join(baseline, name), path.join(stage, name), { recursive: true });
  }
  await fs.symlink(await fs.realpath(path.join(baseline, 'node_modules')), path.join(stage, 'node_modules'), 'dir');
  await fs.copyFile(path.join(trial, 'source/lib/rust-vision-ocr.ts'), path.join(stage, 'lib/rust-vision-ocr.ts'));
  const nativeSearch = await fs.readFile(path.join(trial, 'source/lib/rust-book-search.ts'), 'utf8');
  await fs.writeFile(path.join(stage, 'lib/rust-book-search.ts'), replaceOnce(nativeSearch, 'dataset.wenjianRustTrial', 'dataset.wenjianLocalVision'));
  const platformFile = path.join(stage, 'lib/reader-platform.ts');
  const platform = await fs.readFile(platformFile, 'utf8');
  await fs.writeFile(platformFile, replaceOnce(platform,
    ' if(book.cloudFile){',
    " if(book.cloudFile&&document.documentElement.dataset.wenjianLocalCandidate!=='true'){"));
  const searchFile = path.join(stage, 'components/book-search.tsx');
  let search = await fs.readFile(searchFile, 'utf8');
  search = replaceOnce(search,
    "import type {LibraryBook,Notebook} from '@/lib/notebook';",
    "import {findBookTextBatch} from '@/lib/rust-book-search';\nimport type {LibraryBook,Notebook} from '@/lib/notebook';");
  search = replaceOnce(search,
    '  const results:BookSearchHit[]=[];let skipped=0,failed=0,nativePages=0,scanned=0,total=0;',
    `  const results:BookSearchHit[]=[];let skipped=0,failed=0,nativePages=0,scanned=0,total=0;
  const pending:Array<{page:number;text:string}>=[];
  async function findPendingPages(){
   if(!pending.length)return;const batch=pending.splice(0);
   const matches=await findBookTextBatch(batch.map(item=>item.text),needle,controller.signal);
   if(!isCurrent())return;
   batch.forEach(({page},index)=>matches[index].slice(0,201-results.length).forEach((match,occurrence)=>results.push({...match,query:needle,occurrence,location:\`pdf:\${page}\`,label:\`第 \${page} 页\`})));
  }`);
  search = replaceOnce(search,
    'findBookText(value,needle,201-results.length).forEach((match,occurrence)=>results.push({...match,query:needle,occurrence,location:`pdf:${page}`,label:`第 ${page} 页`}));',
    'pending.push({page,text:value});');
  search = replaceOnce(search,
    '    if(!isCurrent())return;scanned=i+1;',
    "    if(book.format==='pdf'&&(i%8===0||i===total-1))await findPendingPages();\n    if(!isCurrent())return;scanned=i+1;");
  await fs.writeFile(searchFile, search);
  const notebookFile = path.join(stage, 'lib/notebook.ts');
  const notebook = await fs.readFile(notebookFile, 'utf8');
  await fs.writeFile(notebookFile, replaceOnce(notebook,
    'rotation?:number; preferOcr?:boolean; at:string };',
    "rotation?:number; preferOcr?:boolean; engine?:'tesseract'|'macos-vision'; at:string };"));

  const editorFile = path.join(stage, 'components/book-note-editor.tsx');
  let editor = await fs.readFile(editorFile, 'utf8');
  editor = replaceOnce(editor,
    " const engaged=useRef(isOpen);",
    " const switching=useRef(false);\n const engaged=useRef(isOpen);");
  editor = replaceOnce(editor,
    'function start(req:ReadingEditorRequest){setNavigating(true);',
    `function start(req:ReadingEditorRequest){
  // Finish the current IME composition before disabling inputs from this editor.
  if(composing.current&&scroll.current?.contains(document.activeElement))(document.activeElement as HTMLElement).blur();
  switching.current=true;setNavigating(true);`);
  editor = replaceOnce(editor,
    'if(navigation.current===job&&mounted.current)setNavigating(false);',
    'if(navigation.current===job){switching.current=false;if(mounted.current)setNavigating(false);}');
  editor = replaceOnce(editor,
    'const live=current.current!;const next=existing!;',
    'const live=current.current;if(live?.note.id!==d.note.id)return;const next=existing!;');
  editor = replaceOnce(editor,
    "async function list(){try{await flush();if(current.current)current.current={...current.current,viewMode:'list'};setMode('list');}catch(e){fail(e);}}",
    "async function list(){if(!switching.current)await start({id:crypto.randomUUID(),kind:'list'}).catch(fail);}");
  editor = editor.replaceAll("inert={mode==='list'}", "inert={mode==='list'||navigating}");
  editor = replaceOnce(editor,
    'onSaveRelation={async next=>{documentChange(next);await enqueue(persist);}}',
    "onSaveRelation={async next=>{if(switching.current||current.current?.note.id!==n.id)throw Error('正在切换笔记，请稍后保存这条联系。');documentChange(next);await enqueue(persist);}}");
  editor = replaceOnce(editor,
    'onChange={documentChange} onInsert={captureSource} onCaret={offset=>positionChanged({caret:offset})}',
    `onChange={(next,sources)=>{if(!switching.current&&current.current?.note.id===n.id)documentChange(next,sources);}} onInsert={(source,offset)=>{if(switching.current||current.current?.note.id!==n.id)throw Error('请等待笔记切换完成。');return captureSource(source,offset);}} onCaret={offset=>{if(current.current?.note.id===n.id)positionChanged({caret:offset});}}`);
  await fs.writeFile(editorFile, editor);

  const readerFile = path.join(stage, 'components/library-reader.tsx');
  let reader = await fs.readFile(readerFile, 'utf8');
  reader = replaceOnce(reader,
    "import {flushEditors} from '@/lib/flush-editors';",
    "import {flushEditors} from '@/lib/flush-editors';\nimport {recognizeMacVision} from '@/lib/rust-vision-ocr';");
  reader = replaceOnce(reader,
    "const {createWorker}=await import('tesseract.js');const windows=isWindowsReader(),desktop=isDesktopReader();setOcrProgress('加载识别引擎');",
    "const desktop=isDesktopReader();const nativeOcr=document.documentElement.dataset.wenjianLocalVision==='true';\n   const loadFallback=async()=>{const {createWorker}=await import('tesseract.js');setOcrProgress('加载识别引擎');");
  reader = replaceOnce(reader,
    "worker=await (isOptimizedReader()||isDesktopReader()?windowsOcrRef.current.acquire(create,logger,task.signal):create(logger));if(!stillCurrent())return;ocrWorkerRef.current=worker;setOcrProgress('准备识别');",
    "worker=await (isOptimizedReader()||isDesktopReader()?windowsOcrRef.current.acquire(create,logger,task.signal):create(logger));ocrWorkerRef.current=worker;};\n   if(!nativeOcr){await loadFallback();if(!stillCurrent())return;}setOcrProgress('准备识别');");
  reader = replaceOnce(reader,
    "const backgroundPixels=isOptimizedReader()||pdfModeRef.current==='continuous',context=ocrCanvas.getContext",
    "const backgroundPixels=nativeOcr||isOptimizedReader()||pdfModeRef.current==='continuous',context=ocrCanvas.getContext");
  reader = replaceOnce(reader,
    "   ocrEngineBusyRef.current=worker;await waitForOcr(worker.setParameters",
    `   let lines:OcrLine[]=[],text='',engine:OcrCacheEntry['engine']='tesseract';
   if(nativeOcr&&ocrImage instanceof Uint8Array){
    try{setOcrProgress('识别中');const detected=await recognizeMacVision(ocrImage,task.signal);if(!stillCurrent())return;lines=detected.lines;text=detected.text;engine='macos-vision';}
    catch(error){if(task.signal.aborted||!stillCurrent())return;}
   }
   if(!lines.length){if(!worker)await loadFallback();if(!stillCurrent())return;
   ocrEngineBusyRef.current=worker;await waitForOcr(worker.setParameters`);
  reader = replaceOnce(reader,
    'let paragraphId=0;const lines:OcrLine[]=blocks.flatMap',
    'let paragraphId=0;lines=blocks.flatMap');
  reader = replaceOnce(reader,
    "const text=cleanReadingText(result.data.text);if(lines.length&&pdfModeRef.current==='single')",
    "text=cleanReadingText(result.data.text);}\n   if(lines.length&&pdfModeRef.current==='single')");
  reader = replaceOnce(reader,
    'lines,version:OCR_VERSION,rotation,preferOcr,at:',
    'lines,version:OCR_VERSION,rotation,preferOcr,engine,at:');
  await fs.writeFile(readerFile, reader);

  const spa = path.join(stage, 'work/mac-app/local-spa');
  execFileSync(process.execPath, [path.join(stage, 'node_modules/vite/bin/vite.js'), 'build', '--config', path.join(spa, 'vite.config.mjs'), '--configLoader', 'native'], {
    cwd: stage, stdio: 'inherit', env: { ...process.env, WENJIAN_BUILD_PLATFORM: 'mac' },
  });
  const dist = path.join(spa, 'dist');
  const originalIndex = await fs.readFile(path.join(staticDir, 'index.html'), 'utf8');
  const changedIndex = await fs.readFile(path.join(dist, 'index.html'), 'utf8');
  const styles = value => Array.from(value.matchAll(/href="(\/assets\/[^\"]+\.css)"/g), match => match[1]);
  const previousStyles = styles(originalIndex), builtStyles = styles(changedIndex);
  if (previousStyles.length !== builtStyles.length) throw Error('界面样式入口数量改变，停止打包。');
  for (const [index, built] of builtStyles.entries()) {
    // Only behavior changes. Reuse the exact stylesheet from the installed app.
    await fs.copyFile(path.join(staticDir, previousStyles[index]), path.join(dist, built));
  }
  await fs.cp(path.join(dist, 'assets'), path.join(staticDir, 'assets'), { recursive: true });
  await fs.writeFile(path.join(staticDir, 'index.html'), changedIndex.replace('<html lang="zh-CN">', '<html lang="zh-CN" data-wenjian-local-vision="true" data-wenjian-local-candidate="true">'));
}
