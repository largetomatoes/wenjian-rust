const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function wait(check, description){
  for(let i=0;i<100;i++){if(check())return;await sleep(80);}
  throw new Error(description+" / "+document.querySelector("#notice")?.textContent);
}
async function get(path,options){
  const reply=await fetch(path,options);
  const data=await reply.json();
  if(!reply.ok)throw Error(data.error||String(reply.status));
  return data;
}
async function importBook(name,base64){
  const bytes=Uint8Array.from(atob(base64),c=>c.charCodeAt(0));
  return get("api/import",{method:"POST",headers:{"X-Wenjian-Request":"1","X-Wenjian-Book":name,"X-Wenjian-Profile":(await get("api/settings")).profile},body:new Blob([bytes])});
}
function button(label, root=document){
  const value=[...root.querySelectorAll("button")].find(i=>i.textContent.trim()===label);
  if(!value)throw new Error("button "+label);
  value.click();
}
await wait(()=>document.querySelector("#modal").open || document.querySelector(".section-head"),"startup");
const letter=document.querySelector("#modal");
if(letter.open)button("进入问间",letter);
await wait(()=>!letter.open,"first start");
const pdfBook=await importBook("Smoke.Pdf.pdf",pdfSample);
const epubBook=await importBook("Smoke.Epub.epub",epubSample);
document.querySelector('[data-view="library"]').click();
await wait(()=>document.querySelectorAll(".book-open").length===2,"library");
[...document.querySelectorAll(".book-open")].find(node=>node.querySelector("small").textContent.includes("EPUB")).click();
await wait(()=>document.querySelector(".epub-text")?.textContent.length>0,"EPUB text");
const epub=await get("api/book/"+epubBook);
const chapter=epub.toc.find(t=>t.page===1);
if(!chapter)throw Error("missing sample chapter");
document.querySelector("#chapter-list").click();
await wait(()=>document.querySelector(".toc-drawer input"),"chapter search");
const query=document.querySelector(".toc-drawer input");
query.value=chapter.title;query.dispatchEvent(new Event("input"));
button(chapter.title,letter);
await wait(()=>document.querySelector(".epub-text")?.textContent.length>120,"EPUB pagination");
await sleep(500);
const rail=document.querySelector(".epub-text");
const walker=document.createTreeWalker(rail,NodeFilter.SHOW_TEXT);
let found=false;
while(walker.nextNode()&&!found){
  const text=walker.currentNode;
  if(!text.textContent.trim())continue;
  for(let offset=0;offset<text.length-3;offset+=3){
    const range=new Range();range.setStart(text,offset);range.setEnd(text,offset+2);
    const rect=range.getBoundingClientRect();
    if(rect.top<90 || rect.bottom>window.innerHeight-70 || rect.left<0 || rect.right>innerWidth || !rect.width)continue;
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    if(getSelection().isCollapsed||getSelection().toString().trim().length===0)continue;
    text.parentElement.dispatchEvent(new PointerEvent("pointerup",{bubbles:true,button:0,clientX:rect.left,clientY:rect.top}));
    found=true;
    break;
  }
}
if(!found)throw new Error("no selectable text");
await wait(()=>document.querySelector(".selection-tools")?.hidden===false,"touch selection toolbar: "+getSelection().toString());
button("高亮",document.querySelector(".selection-tools"));
await wait(()=>document.querySelector(".epub-text [data-mark]"),"EPUB highlight");
const mark=document.querySelector(".epub-text [data-mark]").textContent;
async function clickMark(){
  getSelection().removeAllRanges();
  const target=document.querySelector(".epub-text [data-mark]");
  const rect=target.getBoundingClientRect();
  target.dispatchEvent(new PointerEvent("pointerup",{bubbles:true,button:0,clientX:rect.left,clientY:rect.top}));
  await wait(()=>document.querySelector(".selection-tools")?.hidden===false,"highlight tools");
}
await clickMark();
button("过程笔记",document.querySelector(".selection-tools"));
await wait(()=>letter.open&&letter.querySelector('[aria-label="过程笔记正文"]'),"process dialog");
const process=letter.querySelector("textarea");
process.value="原文旁的批注";
process.dispatchEvent(new Event("input",{bubbles:true}));
button("保存",letter);
await wait(()=>!letter.open,"process save");
const pin=document.querySelector("#process-toggle");
pin.click();
await wait(()=>document.querySelector(".margin-note")?.textContent==="原文旁的批注","annotation margin");
pin.click();
await clickMark();
button("引用到笔记",document.querySelector(".selection-tools"));
await wait(()=>document.querySelector(".citations summary")?.textContent.includes(mark),"citation");

await wait(()=>document.querySelector('[aria-label="笔记板正文"]'),"board");
const editor=document.querySelector('[aria-label="笔记板正文"]');
editor.value+="模拟器测试笔记";
editor.dispatchEvent(new Event("input",{bubbles:true}));
button("+ 新笔记");
await wait(()=>document.querySelector('[aria-label="笔记板正文"]')!==editor,"switch boards");
const second=document.querySelector('[aria-label="笔记板正文"]');
second.value="第二篇";
second.dispatchEvent(new Event("input",{bubbles:true}));
const choose=document.querySelector('[aria-label="本书笔记"]');
choose.value="";choose.dispatchEvent(new Event("change"));
await wait(()=>document.querySelector('[aria-label="笔记板正文"]').value.includes("模拟器测试笔记") && document.querySelector(".citations summary")?.textContent.includes(mark),"reopen original");
button("收起笔记板");
await wait(()=>document.querySelector(".board").hidden,"board close");
if(!document.querySelector(".epub-text").textContent.includes(mark)) throw Error("reflow anchor");
const size=document.querySelector('[aria-label="正文字号"]');
size.value="22";size.dispatchEvent(new Event("change"));
await sleep(200);
button("退出阅读");
await wait(()=>document.querySelectorAll(".book-open").length===2,"return to bookshelf");
const saved=await get("api/notes/"+epubBook+"/default");
if(!saved.body.includes("模拟器测试笔记")||saved.body.includes("第二篇"))throw Error("board data");
[...document.querySelectorAll(".book-open")].find(node=>node.querySelector("small").textContent.includes("PDF")).click();
await wait(()=>document.querySelector(".pdf-page .textLayer span")?.textContent?.length>0,"PDF.js text");
const page=document.querySelector("#page-number");
page.value="3";
page.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}));
await wait(()=>[...document.querySelectorAll(".pdf-page")].some(node=>node.dataset.page==="2"),"PDF page 3");
const mode=document.querySelector('[aria-label="页面布局"]');
mode.value="continuous";mode.dispatchEvent(new Event("change"));
await wait(()=>document.querySelectorAll(".pdf-slot").length>=3&&document.querySelector(".pdf-slot .pdf-page"),"continuous layout");
await sleep(250);
const view=document.querySelector(".reader-viewport");
view.scrollTop=0;
await wait(()=>page.value==="1","continuous reverse jump");
view.scrollTop=view.scrollHeight;
await wait(()=>document.querySelector(".pdf-slot:last-child .pdf-page .textLayer span"),"PDF last page");
if(view.querySelectorAll("canvas").length>4)throw Error("too many PDF canvas layers");
mode.value="single";mode.dispatchEvent(new Event("change"));
await wait(()=>!document.querySelector(".pdf-slot") && document.querySelector(".pdf-page .textLayer span"),"return to one page");
const app=await get("api/settings");
if(app.profile){
  const cloud=async(profile)=>get("api/cloud",{method:"POST",headers:{"X-Wenjian-Request":"1","X-Wenjian-Profile":profile},body:JSON.stringify({operation:"status"})});
  const initial=await cloud(app.profile);
  if(initial.current!==app.profile || initial.busy) throw Error("cloud status");
  let rejected=false;
  try {await cloud("wrong");} catch {rejected=true;}
  if(!rejected)throw Error("stale library accepted");
  button("设置");
  await wait(()=>letter.open,"settings");
  button("坚果云同步",letter);
  await wait(()=>letter.textContent.includes("正在使用"),"cloud library");
  button("×",letter);
}
return {passed:true,pdf:pdfBook,epub:epubBook,viewport:innerWidth};
