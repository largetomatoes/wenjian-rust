// For a fresh, disposable Windows runner only. WebView2 is local to this job.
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
const invisibleTime=1300;
async function install(file){
 console.log("Installing",path.basename(file));
 const setup=spawn(file,["/S", "/D="+root],{windowsVerbatimArguments:true});
 const status=await new Promise(resolve=>setup.on('exit',resolve));
 assert.equal(status,0,'silent install');
 assert(fs.existsSync(exe));
 assert(fs.existsSync(path.join(root,"resources/pdf/build/pdf.worker.mjs")));
}
async function launch(file,port){
 await install(file);
 console.log("Installed. Starting WebView2");
 const app=spawn(exe,[],{cwd:root,env:{...process.env,WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:"--disable-gpu --remote-debugging-port="+port}});
 const endpoint='http://127.0.0.1:'+port;
 app.on("exit",code=>console.log("App exited",code));
 app.stderr.on("data",s=>console.log("Wenjian:",s.toString().slice(0,480)));
 await wait(5000);
 const ps=cmd=>execFileSync('pwsh',['-NoProfile','-Command',cmd],{encoding:'utf8'}).trim();
 console.log(ps(`$p=Get-Process -Id ${app.pid}
 $p | Select-Object ProcessName,MainWindowTitle,Responding,MainWindowHandle | ConvertTo-Json
 Write-Output ("WebViews "+@(Get-Process msedgewebview2 -ErrorAction SilentlyContinue).Count)
 Write-Output ("Local files: "+((Get-ChildItem -Path ($env:LOCALAPPDATA + '/WenjianRust') -Name -ErrorAction SilentlyContinue) -join ','))
 Get-CimInstance Win32_Process -Filter ('ParentProcessId='+$p.Id) | Select-Object Name,ProcessId | ConvertTo-Json
 if($p.MainWindowHandle -ne 0){
  Add-Type -AssemblyName UIAutomationClient
  $win=[System.Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle)
  Write-Output $win.Current.ClassName
  Write-Output $win.Current.Name
  $win.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) | Select-Object -First 12 | ForEach-Object { Write-Output ($_.Current.ClassName+': '+$_.Current.Name) }
 }
 exit 0`));
 await until(()=>fetch(endpoint+'/json/version').then(r=>r.ok).catch(()=>false),'No WebView2 runtime or startup failed');
 const client=await chromium.connectOverCDP(endpoint);
 const page=await until(()=>client.contexts().flatMap(c=>c.pages()).find(p=>p.url().startsWith('http://127.0.0.1:')),"No editor");
 await page.waitForFunction(()=>typeof window.wenjianClose==="function");
 console.log("WebView2 ready");
 return {app,client,page};
}
async function close({app,client,page}){
 await page.evaluate(()=>{void window.wenjianClose(false)}).catch(()=>{});
 await until(()=>app.exitCode===0,'App did not exit normally');
 await client.close().catch(()=>{});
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
 await browser.close();
 seed.kill();await until(()=>seed.exitCode!==null||seed.signalCode,'old fixture did not close');
 console.log("0.1 Rust server created card");
 const now=await launch(path.resolve('candidate.exe'),9226);
 const page=now.page;
 assert(await page.evaluate(async()=>(await (await fetch("api/cards?")).text()).includes("From v0.1 QA")),'card migration');
 console.log("PASS custom directory install, overlay, card migration");
 const sample=type=>fs.readFileSync("tests/fixtures/reading."+type).toString("base64");
 const script=fs.readFileSync("tests/portable-reader.js","utf8");
 const result=await page.evaluate(new Function("return async ({pdfSample,epubSample})=>{"+script+"}")(),{pdfSample:sample("pdf"),epubSample:sample("epub")});
 assert(result.passed);console.log("PASS WebView2 PDF, EPUB, multi-note, citations");
 const pw=cmd=>execFileSync('pwsh',['-NoProfile','-Command',cmd],{encoding:'utf8'}).trim();
 const proc="(Get-Process -Id "+now.app.pid+")";
 assert.equal(pw(proc+".CloseMainWindow()"),"True");
 await wait(invisibleTime);
 assert.equal(now.app.exitCode,null);
 assert.equal(pw(proc+".MainWindowHandle"),"0");
 const next=spawn(exe,[]);
 await until(()=>next.exitCode===0,"single instance");
 await until(()=>pw(proc+".MainWindowHandle")!=="0","tray restore");
 await close(now);
 console.log("PASS tray hide, reopen, save and quit");
}
main().catch(e=>{console.error(e.message);process.exit(1)});
