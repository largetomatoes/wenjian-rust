// Run inside the UI of the old and new Rust services. No file or database
// edits: exercise the app's own import, annotation and draft formats.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const samples = () => Object.fromEntries(['pdf','epub'].map(format => [
  format, fs.readFileSync(path.join(__dirname,'fixtures','reading.'+format)).toString('base64')
]));

async function populate(page) {
  return page.evaluate(async files => {
    async function post(url,headers,body) {
      const response = await fetch(url,{method:'POST',headers:{'X-Wenjian-Request':'1',...headers},body});
      const value = await response.json();
      if (!response.ok) throw Error(url+' '+JSON.stringify(value));
      return value;
    }
    const change = (action,values) => post('api/change',{'Content-Type':'application/json'},JSON.stringify({action,...values}));
    const books = {};
    for (const [format,data] of Object.entries(files)) {
      books[format] = await post('api/import',{'X-Wenjian-Book':'Before.'+format},Uint8Array.from(atob(data),c=>c.charCodeAt(0)));
    }
    const book = books.pdf;
    const anchor = {page:0,start:0,len:6,quote:'Page 1',rects:[{x:16,y:10,width:20,height:12}]};
    await change('highlight',{book,anchor,color:1});
    await change('process_commit',{draft:{source:book,anchor,body:'旧版的批注'}});
    await change('save_note',{book,id:null,title:'第一篇',body:'第一页的想法',commit:true});
    const id = await change('new_note',{book});
    await change('save_note',{book,id,title:'第二篇',body:'暂时写到这里…',commit:false});
    await change('process_draft',{draft:{source:book,anchor:{...anchor,page:1,quote:'Page 2'},body:'未提交的批注 📖'}});
    const chapter=await (await fetch('chapter/'+books.epub+'/1/text')).json();
    if (!chapter.text?.length) throw Error("Old EPUB chapter missing");
    return {books,id,text:chapter.text};
  },samples());
}

async function verify(page,expected,store) {
  for (const [format,book] of Object.entries(expected.books)) {
    assert.match(book,/^[0-9a-f]{64}$/);
    assert.equal(fs.readFileSync(path.join(store,'library',book+'.'+format)).toString('base64'),samples()[format],format+' file mismatch');
  }
  const result = await page.evaluate(async ({books,id,files,text}) => {
    const read = async url => {
      const r=await fetch(url);
      if(!r.ok)throw Error(url+' '+r.status);
      return r.json();
    };
    const chapter=await read('chapter/'+books.epub+'/1/text');
    if(chapter.text!==text)throw Error("EPUB chapter changed");
    const pdf=await fetch('file/'+books.pdf);
    if(!pdf.ok || (await pdf.arrayBuffer()).byteLength!==atob(files.pdf).length)throw Error("PDF cannot reopen");
    const base='api/notes/'+books.pdf+'/';
    return {first:await read(base+'default'),second:await read(base+id),
      marks:await read('api/marks/'+books.pdf+'/0'), draft:await read('api/process-draft')};
  },{...expected,files:samples()});
  assert.equal(result.first.body,'第一页的想法');
  assert.equal(result.second.body,'暂时写到这里…');
  assert.equal(result.second.draft,true);
  assert.equal(result.marks.length,2);
  assert(result.marks.some(m=>m.anchor.quote==='Page 1' && m.note==='旧版的批注'));
  assert.equal(result.draft.body,'未提交的批注 📖');
  assert.equal(result.draft.source,expected.books.pdf);
  assert.equal(result.draft.anchor.page,1);
  await page.locator('[data-view="library"]').click();
  await page.getByRole('button',{name:'继续过程笔记'}).click();
  const modal=page.locator('#modal[open]');
  assert.equal(await modal.locator('[aria-label="过程笔记正文"]').inputValue(),'未提交的批注 📖');
  await modal.getByRole('button',{name:'保存',exact:true}).click();
  await modal.waitFor({state:'hidden'});
  const saved=await page.evaluate(async book=>(await fetch('api/marks/'+book+'/1')).json(),expected.books.pdf);
  assert(saved.some(m=>m.note==='未提交的批注 📖' && m.anchor.quote==='Page 2'));
  await page.getByRole('button',{name:'退出阅读'}).click();
  await page.locator('.book-open').first().waitFor();
  await page.reload();
  await page.locator('.section-head').first().waitFor();
  await page.locator('[data-view="library"]').click();
  await page.locator('.pdf-page .textLayer span').first().waitFor();
  await page.getByRole('button',{name:'退出阅读'}).click();
  await page.locator('.book-open').first().waitFor();
  console.log('PASS 0.1 PDF & EPUB bytes, highlights, annotation, two boards and pending draft recovery');
}

module.exports = {populate,verify};
