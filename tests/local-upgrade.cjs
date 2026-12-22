// Exercise the portable Rust storage and reader on macOS with two native
// --preview executables. Only ever create and reopen throwaway profiles.
const {chromium} = require('playwright');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawn} = require('node:child_process');
const {once} = require('node:events');
const assert = require('node:assert/strict');
const upgrade = require('./portable-upgrade.cjs');
const [previous,current,resources] = process.argv.slice(2).map(p=>fs.realpathSync(p));
assert(previous && current && resources && previous!==current, 'Usage: node tests/local-upgrade.cjs old-reader new-reader pdf-resources');

async function withReader(browser,exe,root,width,height,action) {
  const server=spawn(exe,['--preview',root,resources],{stdio:['ignore','pipe','inherit']});
  const page=await browser.newPage({viewport:{width,height}});
  page.setDefaultTimeout(10000);
  try {
    const url=await new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>reject(Error('Local reader did not start')),15000);
      server.stdout.once('data',v=>{clearTimeout(timer);resolve(v.toString().trim());});
      server.once('exit',()=>{clearTimeout(timer);reject(Error('Reader stopped'));});
    });
    assert(url.startsWith('http://127.0.0.1:'));
    if(width!==1366)await page.route('**/api/settings',async route=>{
      const res=await route.fetch();
      await route.fulfill({response:res,json:{...await res.json(),mobile:true}});
    });
    const errors=[];
    page.on('pageerror',e=>errors.push(e.message));
    await page.goto(url);
    await action(page);
    assert.deepEqual(errors,[]);
  } finally {
    await page.close();
    if(server.exitCode===null && !server.signalCode){
      const end=once(server,'exit');
      server.kill();
      await end;
    }
  }
}

async function rotate(page,width,height) {
  const text=await page.locator('.epub-text').textContent();
  const dims=width===1366 ? [[1040,700],[1400,760],[1120,675],[width,height]]
                          : [[390,812],[844,390],[810,1080],[1200,790],[width,height]];
  for(const [w,h] of dims) {
    await page.setViewportSize({width:w,height:h});
    await page.waitForTimeout(220);
    assert.equal(await page.locator('.epub-text').textContent(),text,'Text changed after resize '+w);
    await page.waitForFunction(()=>{
      const sheet=document.querySelector('.epub-sheet')?.getBoundingClientRect();
      const mark=document.querySelector('.epub-text [data-mark]');
      return sheet && mark && [...mark.getClientRects()].some(r=>r.width>0&&r.top<sheet.bottom&&r.bottom>sheet.top&&r.right>sheet.left&&r.left<sheet.right);
    });
  }
  console.log('PASS resize and anchor',width,dims.length);
}

async function main() {
  const browser=await chromium.launch({channel:process.env.WENJIAN_BROWSER||'chrome',headless:true});
  const base=fs.mkdtempSync(path.join(os.tmpdir(),'wj-qa-upgrade-'));
  try {
    const script=fs.readFileSync(path.join(__dirname,'portable-reader.js'),'utf8');
    const run=new Function("return async ({pdfSample,epubSample})=>{"+script+"}")();
    const sample=type=>fs.readFileSync(path.join(__dirname,'fixtures','reading.'+type)).toString('base64');
    for(const [width,height] of [[1366,810],[390,840],[1080,830]]) {
      const root=path.join(base,String(width));
      let records;
      const open=(exe,action)=>withReader(browser,exe,root,width,height,action);
      await open(previous,async page=>{
        await page.locator('#modal .letter button').click();
        records=await upgrade.populate(page);
      });
      await open(current,async page=>{
        await upgrade.verify(page,records,root);
        await page.exposeFunction('resizeAcrossDevices',()=>rotate(page,width,height));
        const result=await page.evaluate(run,{pdfSample:sample('pdf'),epubSample:sample('epub')});
        assert(result.passed);
      });
      await open(current,async page=>{
        const marks=await page.evaluate(async id=>(await fetch('api/marks/'+id+'/1')).json(),records.books.pdf);
        assert(marks.some(m=>m.note==='未提交的批注 📖'));
      });
      console.log('PASS 0.2 restart after recovery',width);
    }
  } finally {
    await browser.close();
    fs.rmSync(base,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
