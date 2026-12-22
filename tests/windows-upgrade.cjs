// For a fresh, disposable Windows runner only. WebView2 is local to this job.
const upgrade=require('./portable-upgrade.cjs');
const {chromium}=require("playwright-core");
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
const {spawn,execFileSync}=require('node:child_process');
const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function until(get,reason){
 for(let i=0;i<90;i++){let v=await get();if(v)return v;await wait(500);}
 throw Error(reason);
}
const root=path.join(process.env.RUNNER_TEMP,'WenjianTest');
const exe=path.join(root,"问间.exe");

async function install(file){
 console.log("Installing",path.basename(file));
 const setup=spawn(file,["/S", "/D="+root],{windowsVerbatimArguments:true});
 const status=await new Promise(resolve=>setup.on('exit',resolve));
 assert.equal(status,0,'silent install');
 assert(fs.existsSync(exe));
 assert(fs.existsSync(path.join(root,"resources/pdf/build/pdf.worker.mjs")));
}
async function main(){
 assert.equal(process.env.GITHUB_ACTIONS,'true');
 await install(path.resolve('old.exe'));
 const store=path.join(process.env.LOCALAPPDATA,'WenjianRust','资料库');
 const seed=spawn(exe,['--preview',store,path.join(root,'resources')]);
 seed.stderr.on('data',s=>console.log(s.toString().slice(0,250)));
 const url=await Promise.race([new Promise(resolve=>seed.stdout.once('data',v=>resolve(v.toString().trim()))),wait(15000).then(()=>{throw Error('No preview server')})]);
 assert(url.startsWith('http://127.0.0.1:'));
 const browser=await chromium.launch({channel:'msedge'});
 const old={page:await browser.newPage()};
 await old.page.goto(url);
 await old.page.waitForSelector("#modal[open]");
 await old.page.evaluate(()=>document.querySelector("#modal .letter button").click());
 assert(await old.page.evaluate(async()=> (await fetch('api/change',{method:'POST',headers:{"Content-Type":"application/json","X-Wenjian-Request":"1"},body:JSON.stringify({action:'new_card',content:{kind:'idea',quote:'From v0.1 QA',thought:'From v0.1 QA',source:'',tags:[]}})})).ok));
 const records=await upgrade.populate(old.page);
 await browser.close();
 seed.kill();await until(()=>seed.exitCode!==null||seed.signalCode,'old fixture did not close');
 console.log("0.1 Rust server created card");
 await install(path.resolve('candidate.exe'));
 const service=spawn(exe,['--preview',store,path.join(root,'resources')]);
 const addr=await Promise.race([new Promise(resolve=>service.stdout.once('data',v=>resolve(v.toString().trim()))),wait(15000).then(()=>{throw Error('No upgraded server')})]);
 assert(addr.startsWith('http://127.0.0.1:'));
 const edge=await chromium.launch({channel:'msedge'});
 const page=await edge.newPage();
 await page.goto(addr);
 assert(await page.evaluate(async()=>(await (await fetch("api/cards?")).text()).includes("From v0.1 QA")),'card migration');
 console.log("PASS custom directory install, overlay, card migration");
 await upgrade.verify(page,records,store);
 const sample=type=>fs.readFileSync("tests/fixtures/reading."+type).toString("base64");
 const script=fs.readFileSync("tests/portable-reader.js","utf8");
 const result=await page.evaluate(new Function("return async ({pdfSample,epubSample})=>{"+script+"}")(),{pdfSample:sample("pdf"),epubSample:sample("epub")});
 assert(result.passed);console.log("PASS installed Rust reader in Edge: PDF, EPUB, multi-note, citations");
 await edge.close();
 service.kill();
 await until(()=>service.exitCode!==null||service.signalCode,'test editor did not close');
 execFileSync('pwsh',['-NoProfile','-File','tests/tray-runner.ps1',exe],{stdio:'inherit',timeout:100000});
}
main().catch(e=>{console.error(e.message);process.exit(1)});
