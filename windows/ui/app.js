import { createReader, unpackBoard, packBoard } from "./reading.js";

const workspace = document.querySelector("#workspace");
const modal = document.querySelector("#modal");
const notice = document.querySelector("#notice");
const file = document.querySelector("#file");
let noticeTimer, currentView = "questions", activePage, pendingEditor;
let settings;
const reader = createReader({ api, change, element, tell, dialog, autosaver, mount: workspace, onExit: () => navigate("library") });

function element(tag, attributes = {}, ...children) {
  const item = document.createElement(tag);
  for (const [key, value] of Object.entries(attributes)) {
    if (key.startsWith("on")) item.addEventListener(key.slice(2), value);
    else if (key === "class") item.className = value;
    else if (key === "data") Object.assign(item.dataset, value);
    else if (value !== false && value != null) item.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children.flat()) if (child != null) item.append(child);
  return item;
}

async function api(path, options) {
  if(settings?.profile && options?.method==="POST"){
    options.headers={...options.headers,"X-Wenjian-Profile":settings.profile};
  }
  const reply = await fetch(path, options);
  const data = await reply.json();
  if (!reply.ok) throw new Error(data.error || "无法完成这项操作。");
  return data;
}

function change(action, data = {}) {
  return api("api/change", {method: "POST", headers: {"Content-Type":"application/json",
    "X-Wenjian-Request": "1"}, body: JSON.stringify({ ...data, action }) });
}

function tell(message, error = false) {
  clearTimeout(noticeTimer);
  notice.textContent = message;
  notice.classList.toggle("error", error);
  notice.hidden = false;
  if (!error) noticeTimer = setTimeout(() => { notice.hidden = true; }, 3100);
}

const guard = action => async event => {
  try { await action(event); } catch (error) { tell(error.message, true); }
};
const button = (label, click, css = "") => element("button", {class: css, onclick: guard(click)}, label);
const input = (placeholder, value = "") => Object.assign(element("input", {placeholder, "aria-label":placeholder}), {value});
const textarea = (placeholder, value = "") => Object.assign(element("textarea", {placeholder, "aria-label":placeholder}), {value});

function requestModalClose(){
  if(typeof modal.requestClose==="function")modal.requestClose();
  else if(modal.dispatchEvent(new Event("cancel",{cancelable:true})))modal.close();
}

function dialog(title, content) {
  if (modal.open) modal.close();
  const closer = button("×", requestModalClose, "quiet");
  closer.setAttribute("aria-label","关闭");
  modal.replaceChildren(element("header",{class:"dialog-header"},element("h2",{},title),closer), content);
  modal.showModal();
  return modal;
}

function autosaver(capture, save) {
  let timer, running = Promise.resolve(), dirty = false;
  let available = true;
  function flush() {
    clearTimeout(timer);
    if (!dirty || !available) return running;
    dirty = false;
    const payload = capture();
    running = running.catch(() => {}).then(() => save(payload)).catch(error => {
      dirty = true;
      tell(error.message,true);
      throw error;
    });
    return running;
  }
  return {
    touch() { dirty = true; clearTimeout(timer); timer=setTimeout(() => { void flush().catch(() => {}); },425); },
    flush,
    close() { available=false; clearTimeout(timer); },
  };
}

function requireDraftFlush(event) {
  if (!pendingEditor) return;
  event.preventDefault();
  const edit = pendingEditor;
  void edit.flush().then(() => {
    if (pendingEditor !== edit) return;
    edit.close();
    pendingEditor = null;
    modal.close();
  }).catch(() => {});
}
modal.addEventListener("cancel", requireDraftFlush);

let navigationId=0;
async function navigate(view,resume=false) {
  const request=++navigationId;
  const entering=view==="library"&&currentView!=="library";
  if (pendingEditor) {
    await pendingEditor.flush();
    pendingEditor.close();
    pendingEditor = null;
  }
  modal.close();
  await reader.close();
  if(request!==navigationId)return;
  currentView = view;
  document.querySelectorAll("[data-view]").forEach(node => node.setAttribute("aria-current", String(node.dataset.view === view)));
  const draw = {questions: showQuestions, library: showLibrary, cards: showCards, articles: showArticles}[view];
  if(entering&&resume){
    const catalog=await api("api/catalog");
    if(request!==navigationId)return;
    if(catalog.recent){
      try{await reader.open(catalog.recent);return;}
      catch(error){
        if(request!==navigationId)return;
        await reader.close();
        tell("上次阅读的书暂时无法打开，请从书库中选择。",true);
      }
    }
  }
  await draw();
}

function heading(name, ...tools) {
  return element("header",{class:"section-head"},element("h1",{},name),element("div",{class:"actions"},tools));
}

function showEmpty(message) {
  return element("p",{class:"empty"},message);
}

async function askName(title, placeholder, accept) {
  const name=input(placeholder);
  const form=element("form",{class:"dialog-form"},name,
    element("button",{class:"primary",type:"submit"},"添加"));
  form.onsubmit=guard(async e=>{
    e.preventDefault();
    if(!name.value.trim()) {name.focus();return;}
    await accept(name.value.trim());
  });
  dialog(title,form);
  name.focus();
}

async function showQuestions() {
  const questions=await api("api/questions");
  const roots=questions.filter(q=>q.parent==null);
  if (!roots.some(q=>q.id===activePage)) activePage=roots[0]?.id;
  const addRoot=button("+ 问题页",()=>askName("新问题页","核心问题",async title=>{
    activePage=await change("new_question",{title});
    modal.close();
    await showQuestions();
  }),"primary");
  const cross=button("交叉思考",()=>newCross(questions));
  cross.disabled=roots.length===0;
  const tabs=element("div",{class:"page-tabs"},roots.map(q=>{
    const tab=button(q.title,()=>{activePage=q.id;return showQuestions();});
    tab.setAttribute("aria-current",String(q.id===activePage));
    return tab;
  }));
  const root=roots.find(q=>q.id===activePage);
  const map=element("div",{class:"question-canvas"});
  if (root) {
    const byParent=new Map();
    for(const item of questions){
      if(item.parent==null) continue;
      const group=byParent.get(item.parent)||[];
      group.push(item);
      byParent.set(item.parent,group);
    }
    const seen=new Set();
    const make=(q,number)=>{
      if(seen.has(q.id)) return null;
      seen.add(q.id);
      const face=button("",()=>questionEditor(q.id),"question-tile");
      face.dataset.question=String(q.id);
      face.append(element("small",{},q.parent==null?"核心问题":q.answer?"回答":number),element("strong",{},q.title));
      const items=(byParent.get(q.id)||[]).filter(child=>!child.cross);
      const item=element("div",{class:`question-branch ${q.parent==null?"root":""}`},face);
      if(items.length) item.append(element("div",{class:"question-children"},items.map(child=>make(child,q.parent==null?`${child.ordinal}`:`${number}.${child.ordinal}`))));
      return item;
    };
    map.append(make(root,""));
    const crossNodes=(byParent.get(root.id)||[]).filter(q=>q.cross);
    if(crossNodes.length) map.append(element("section",{class:"cross-list", "aria-label":"交叉思考"},crossNodes.map(q=>{
      const links=(q.sources||[]).map(id=>questions.find(candidate=>candidate.id===id)).filter(Boolean);
      return element("details",{},
        element("summary",{},`X${q.cross} · ${q.title}`),
        element("div",{class:"cross-sources"},links.map(link=>button(link.title,()=>questionEditor(link.id)))),
        make(q,`X${q.cross}`)
      );
    })));
  } else {
    map.append(element("div",{class:"start-question"},element("h2",{},"你想长期思考什么？"),button("写下核心问题",()=>addRoot.click(),"primary")));
  }
  workspace.replaceChildren(heading("问题图",cross,addRoot),tabs,map);
}

async function newCross(questions) {
  const form=element("form",{class:"dialog-form"});
  const title=input("交叉思考标题");
  const items=element("div",{class:"checklist"});
  for(const q of questions) {
    if(q.answer||q.parent==null) continue;
    items.append(element("label",{},element("input",{type:"checkbox",value:q.id}),q.title));
  }
  form.append(title,items,element("button",{class:"primary",type:"submit"},"创建"));
  form.onsubmit=guard(async event=>{
    event.preventDefault();
    const sources=[...items.querySelectorAll(":checked")].map(node=>Number(node.value));
    await change("new_cross",{root:activePage,title:title.value,sources});
    modal.close();
    await showQuestions();
  });
  dialog("交叉思考",form);
}

async function questionEditor(id) {
  const data=await api(`api/question/${id}`);
  const title=input("问题标题",data.title);
  const body=textarea("写下你的思考",data.body);
  const reason=input("为什么修改",data.draft?data.reason:"");
  const payload=()=>({id,title:title.value,body:body.value,reason:reason.value});
  const drafts=autosaver(payload, data=>change("save_question",{...data,commit:false}));
  pendingEditor=drafts;
  for(const node of [title,body,reason]) node.oninput=()=>drafts.touch();
  const save=button("保存版本",async()=>{
    await drafts.flush();
    await change("save_question",{...payload(),commit:true});
    drafts.close();pendingEditor=null;modal.close();await showQuestions();
  },"primary");
  const child=kind=>async()=>{
    await drafts.flush();
    drafts.close();pendingEditor=null;
    await askName(kind==="answer"?"添加回答":"添加子问题","标题",async name=>{
      const result=await change("new_question",{parent:id,title:name,answer:kind==="answer"});
      await showQuestions();
      await questionEditor(result);
    });
  };
  const history=element("details",{class:"history"},element("summary",{},"修改记录"));
  for(const entry of data.history) history.append(button(
    `${new Date(entry.saved_at).toLocaleString("zh-CN")} · ${entry.reason}`,
    async()=>{
      const record=await api(`api/question/${id}/${entry.version}`);
      const block=element("article",{class:"revision"},element("h3",{},record.title),element("p",{},record.body));
      history.querySelector("article")?.remove();history.append(block);
    },"text-button"));
  const related=element("details",{class:"history"},element("summary",{},`关联阅读 · ${data.readings.length}`),
    data.readings.map(reading=>button(`${reading.book} · ${reading.quote}`,async()=>{
      await drafts.flush();drafts.close();pendingEditor=null;modal.close();
      const item=await api(`api/quote/${reading.id}`);
      await reader.open(item.book,item.anchor);
    },"text-button")));
  dialog("问题",element("div",{class:"dialog-form"},title,body,reason,
    element("footer",{class:"actions"},button("+ 子问题",child("question")),button("+ 回答",child("answer")),save),
    history,related));
}

async function showLibrary() {
  const catalog=await api("api/catalog");
  const search=input("搜索书名或作者");
  search.type="search";
  const folder=element("select",{"aria-label":"文件夹"},element("option",{value:"all"},"全部图书"),
    element("option",{value:"none"},"未分类"),catalog.folders.map(f=>element("option",{value:f.id},f.name)));
  const container=element("div",{class:"books"});
  const render=()=>{
    const text=search.value.trim().toLocaleLowerCase();
    const listings=catalog.books.filter(b=>(folder.value==="all" || String(b.folder??"none")===folder.value)
      && `${b.title} ${b.author}`.toLocaleLowerCase().includes(text));
    container.replaceChildren(...(listings.length?listings.map(book=>{
      const tile=button("",()=>reader.open(book.id),"book-open");
      tile.append(element("small",{},book.format.toUpperCase(),book.finished?" · ✓ 已读":""),element("strong",{},book.title),
        element("span",{},book.author||"作者未填写"));
      const menu=button("⋯",()=>bookInfo(book,catalog.folders),"quiet");
      menu.setAttribute("aria-label",`编辑 ${book.title}`);
      return element("div",{class:"book-tile"},tile,menu);
    }):[showEmpty(catalog.books.length?"没有符合条件的图书。":"导入一本 PDF 或 EPUB 开始阅读。")]));
  };
  search.oninput=render; folder.onchange=render;render();
  workspace.replaceChildren(heading("读书",
    catalog.pending?button("继续过程笔记",()=>reader.resumeProcess()):null,
    window.ipc?button("Zotero",showZotero):null,button("+ 文件夹",()=>askName("新建文件夹","文件夹名称",async name=>{await change("folder",{name});modal.close();await showLibrary();})),
    button("+ 导入书籍",()=>{
      const id=Number(folder.value);
      if(window.ipc){window.ipc.postMessage(id?`import:${id}`:"import");return;}
      file.dataset.folder=folder.value;
      file.click();
    },"primary")),
    element("div",{class:"filters"},search,folder),container);
}

async function showZotero(){
  const filters=element("div",{class:"filters"});
  const list=element("div",{class:"books"});
  const folders=element("select",{"aria-label":"Zotero 文件夹"},element("option",{value:"all"},"全部文献"));
  const search=input("搜索文献名或作者");
  const paging=element("div",{class:"actions"});
  let offset=0, revision=0, lookup;
  async function load(){
    const token=++revision;
    const result=await api(`api/zotero/items/${folders.value}/${offset}?${encodeURIComponent(search.value)}`);
    if(token!==revision || !list.isConnected)return;
    list.replaceChildren(...(result.rows.length?result.rows.map(row=>{
      const tile=button("",()=>openZoteroItem(row),"book-open");
      tile.append(element("strong",{},row.title),element("span",{},row.author||"作者未填写"));
      return element("div",{class:"book-tile"},tile);
    }):[showEmpty("没有符合条件的文献。")]));
    paging.replaceChildren();
    if(result.offset>0)paging.append(button("上一组",async()=>{offset=Math.max(0,offset-80);await load();}));
    if(result.more)paging.append(button("下一组",async()=>{offset+=80;await load();}));
  }
  const refresh=guard(async()=>{
    const list=await api("api/zotero/folders");
    const previous=folders.value;
    folders.replaceChildren(element("option",{value:"all"},"全部文献"),
      ...list.map(folder=>element("option",{value:folder.key},folder.title)));
    if(list.some(x=>x.key===previous))folders.value=previous;
    await load();
  });
  folders.onchange=guard(async()=>{offset=0;await load();});
  search.oninput=()=>{
    clearTimeout(lookup);offset=0;lookup=setTimeout(guard(load),300);
  };
  filters.append(search,folders,button("刷新",refresh));
  workspace.replaceChildren(heading("Zotero",button("读书",showLibrary)),filters,list,paging);
  list.append(showEmpty("正在读取本机 Zotero 文献…"));
  await refresh();
}

async function openZoteroItem(row){
  const open=async attachment=>{
    tell("正在读取 PDF 和 Zotero 批注…");
    const result=await api(`api/zotero/import/${row.key}/${attachment}`,{
      method:"POST",headers:{"X-Wenjian-Request":"1"}
    });
    modal.close();
    await reader.open(result.book);
    if(result.warning)tell(result.warning,true);
  };
  if(row.pdf)return open(row.key);
  const attachments=await api(`api/zotero/attachments/${row.key}`);
  if(!attachments.length)throw Error("这条文献没有可阅读的 PDF 附件。");
  if(attachments.length===1)return open(attachments[0].key);
  dialog(row.title,element("div",{class:"dialog-form"},attachments.map(file=>button(file.title,()=>open(file.key)))));
}

async function bookInfo(book,folders){
  const title=input("书名",book.title),author=input("作者",book.author);
  const folder=element("select",{"aria-label":"所在文件夹"},element("option",{value:""},"未分类"),folders.map(f=>element("option",{value:f.id},f.name)));
  folder.value=book.folder||"";
  const finished=element("input",{type:"checkbox"});
  finished.checked=book.finished;
  dialog("书目信息",element("div",{class:"dialog-form"},title,author,folder,element("label",{},finished," 已读完"),
    button("保存",async()=>{
      await change("book_info",{book:book.id,title:title.value,author:author.value,folder:Number(folder.value)||null,finished:finished.checked});
      modal.close();await showLibrary();
    },"primary")));
}

file.onchange=guard(async()=>{
  const book=file.files[0];if(!book)return;
  const folder=Number(file.dataset.folder);
  const headers={"X-Wenjian-Request":"1","X-Wenjian-Book":encodeURIComponent(book.name)};
  if(folder) headers["X-Wenjian-Folder"]=String(folder);
  tell("正在导入书籍…");
  const id=await api("api/import",{method:"POST",headers,body:book});
  file.value="";
  await reader.open(id);
});

async function showCards() {
  const query=input("搜索卡片内容");
  const grid=element("div",{class:"books"});
  let generation=0;
  const filter=guard(async()=>{
    const time=++generation;
    const data=await api(`api/cards?${encodeURIComponent(query.value)}`);
    if(time!==generation)return;
    grid.replaceChildren(...(data.length?data.map(card=>element("div",{class:"book-tile"},
      button("",()=>cardEditor(card.id),"book-open"))):[showEmpty("想法和暂未归入问题图的问题都可以留在这里。")]));
    data.forEach((card,index)=>grid.children[index].firstChild.append(
      element("small",{},card.kind==="question"?"问题":"想法",card.linked?" · 已关联":""),
      element("strong",{},card.summary||"空白卡片")));
  });
  query.oninput=filter;
  workspace.replaceChildren(heading("卡片集",button("+ 卡片",()=>cardEditor(null),"primary")),element("div",{class:"filters"},query),grid);
  await filter();
}

async function cardEditor(id){
  const card=id?await api(`api/card/${id}`):{content:{kind:"idea",quote:"",thought:"",source:"",tags:[]},links:[]};
  const {content}=card;
  const type=element("select",{"aria-label":"卡片类型"},element("option",{value:"idea"},"想法"),element("option",{value:"question"},"问题"));
  type.value=content.kind;
  const quote=textarea("原话",content.quote),thought=textarea("我的思考",content.thought),source=input("来源",content.source),tags=input("标签（以逗号分隔）",content.tags.join("，"));
  const reason=input("修改原因");
  const questions=await api("api/questions");
  const link=element("select",{"aria-label":"关联问题"},element("option",{value:""},"关联问题（可选）"),questions.map(q=>element("option",{value:q.id},q.title)));
  dialog("卡片",element("div",{class:"dialog-form"},type,quote,thought,source,tags,id?reason:null,link,
    button("保存",async()=>{
      const content={kind:type.value,quote:quote.value,thought:thought.value,source:source.value,tags:tags.value.split(/[,，]/).map(t=>t.trim()).filter(Boolean)};
      const saved=id||await change("new_card",{content});
      if(id)await change("save_card",{id,content,reason:reason.value});
      if(link.value)await change("link_card",{id:saved,question:Number(link.value)});
      modal.close();await showCards();
    },"primary")));
}

async function showArticles(){
  const list=await api("api/articles");
  workspace.replaceChildren(heading("文稿",button("+ 文稿",async()=>articleEditor(await change("new_article")),"primary")),
    element("div",{class:"books"},...(list.length?list.map(a=>element("div",{class:"book-tile"},button(a.title,()=>articleEditor(a.id),"book-open"))):[showEmpty("写作中的文稿会保存在这里。")])));
}

async function articleEditor(id) {
  const article=await api(`api/article/${id}`);
  const title=input("标题",article.title);
  const original=unpackBoard(article.body);
  const body=textarea("写下正文",original.text);
  const data=()=>({id,title:title.value,body:packBoard(body.value,original.citations)});
  const drafts=autosaver(data,payload=>change("save_article",payload));
  pendingEditor=drafts;
  title.oninput=body.oninput=()=>drafts.touch();
  dialog("文稿",element("div",{class:"dialog-form"},title,body,element("footer",{class:"actions"},
    button("导出 Markdown",async()=>{
      await drafts.flush();
      const markdown=await api(`api/markdown/${id}`);
      const url=URL.createObjectURL(new Blob([markdown],{type:"text/markdown"}));
      const anchor=element("a",{href:url,download:"问间文稿.md"});
      anchor.click();
      setTimeout(()=>URL.revokeObjectURL(url),1000);
    }),
    button("保存",async()=>{await drafts.flush();await change("save_article",data());drafts.close();pendingEditor=null;modal.close();await showArticles();},"primary"))));
}

async function letter(initial=false) {
  const text=await api("api/letter");
  const box=element("div",{class:"letter"},text.trim().split(/\n\s*\n/).map(p=>element("p",{},p)),
    button(initial?"进入问间":"关闭",async()=>{await change("read_letter");settings.letter=true;modal.close();},"primary"));
  modal.addEventListener("close",()=>{if(initial&&!settings.letter)void change("read_letter").catch(()=>{});},{once:true});
  dialog("一封给使用者的信",box);
}

async function mobileCloud(){
  const status=element("p",{class:"muted",role:"status"});
  const versions=element("div",{class:"dialog-form"});
  const copies=element("div",{class:"dialog-form"});
  const controls=element("div",{class:"actions"});
  const account=input("坚果云邮箱"),pass=input("第三方应用密码");
  account.type="email";account.autocapitalize="none";account.autocomplete="off";
  pass.type="password";pass.autocomplete="off";
  const send=(operation,extra={})=>api("api/cloud",{method:"POST",headers:{"X-Wenjian-Request":"1","Content-Type":"application/json"},body:JSON.stringify({operation,...extra})});
  let timer,submitting=false;
  const active=()=>modal.open&&status.isConnected;
  function busy(flag){
    for(const b of modal.querySelectorAll(".dialog-form button"))b.disabled=flag;
  }
  async function refresh(){
    clearTimeout(timer);
    if(!active())return;
    const state=await send("status");
    if(!active())return;
    busy(state.busy);
    if(state.busy){
      status.textContent="正在与坚果云传输，请保持问间在前台…";
      timer=setTimeout(()=>refresh().catch(error=>{status.textContent=error.message;busy(false);}),1200);
      return;
    }
    const r=state.result||{};
    status.textContent=r.error||r.message||"仅同步问间 Rust 资料库。";
    versions.replaceChildren(...(r.versions||[]).map(v=>button(
      (v.base?"本机对应 · ":"")+v.books+" 本书 · "+v.id.slice(0,8)+" · 下载副本",
      ()=>run("pull_version",{id:v.id}))));
    copies.replaceChildren();
    for(const [ts,profile] of [[null,"original"],...state.copies]){
      const label=profile==="original"?"本机原资料库":"云端副本 · "+(ts?new Date(ts*1000).toLocaleString():profile.slice(-8));
      if(profile===state.current)copies.append(element("strong",{},"正在使用 · "+label));
      else copies.append(button((profile===r.downloaded?"打开刚下载的副本":"切换到 "+label),()=>run("switch",{profile}),profile===r.downloaded?"primary":""));
    }
  }
  async function run(action,data={}){
    if(submitting)return;
    submitting=true;
    busy(true);
    try{
      await pendingEditor?.flush();await reader.flush();
      const result=await send(action,data);
      if(result.reload){location.reload();return;}
      await refresh();
    }catch(error){status.textContent=error.message;busy(false);}
    finally{submitting=false;}
  }
  const connect=button("验证并保存连接",()=>{
    const password=pass.value;pass.value="";
    return run("connect",{account:account.value.trim(),password});
  },"primary");
  controls.append(button("检查连接",()=>run("check")),button("上传本机资料",()=>run("push")),
    button("下载独立副本",()=>run("pull")),button("查看云端版本",()=>run("review")));
  const credentials=element("details",{},element("summary",{},"连接或更换账号"),
    element("div",{class:"dialog-form"},account,pass,connect,button("清除连接",()=>run("forget"),"quiet")));
  dialog("坚果云同步",element("div",{class:"dialog-form"},status,credentials,controls,versions,
    element("p",{class:"muted"},"包含笔记与书籍。下载后手动打开副本，可随时切回本机原资料库。"),copies));
  modal.addEventListener("close",()=>{if(!active())clearTimeout(timer);},{once:true});
  await refresh();
}

function nutstore(){
  if(settings.mobile)return mobileCloud();
  const operate=async operation=>{
    await pendingEditor?.flush();
    await reader.flush();
    window.ipc.postMessage(JSON.stringify({operation}));
  };
  const account=input("坚果云邮箱");
  account.type="email";
  account.maxLength=300;
  account.autocomplete="off";
  const password=input("第三方应用密码");
  password.type="password";
  password.maxLength=500;
  password.autocomplete="off";
  const register=button("验证并保存连接", async()=>{
    const value=password.value;
    if(!account.value.trim()||!value.trim())throw Error("请输入坚果云邮箱和第三方应用密码。");
    await reader.flush();
    password.value="";
    window.ipc.postMessage(JSON.stringify({operation:"connect",account:account.value.trim(),password:value}));
  },"primary");
  dialog("坚果云同步",element("div",{class:"dialog-form"},
    element("p",{class:"muted"},"连接会保存在 Windows 凭据管理器中。"),
    account,password,register,
    element("div",{class:"actions"},
      button("检查连接",()=>operate("check")),
      button("上传本机资料",()=>operate("push")),
      button("下载到新资料库",()=>operate("pull")),button("查看云端版本",()=>operate("review"))),
    element("p",{class:"muted"},"下载包含笔记和书籍。退出再打开后进入下载的副本。"),
    button("清除已保存的连接",()=>operate("forget"),"quiet")));
}

document.querySelector("#settings").onclick=guard(async()=>{
  const actions=element("div",{class:"dialog-form"});
  if(window.ipc||settings?.mobile)actions.append(button("坚果云同步",nutstore));
  for (const [name,action] of [["完整备份","backup"],["从 Mac 或 Windows 恢复资料库","restore"],["打开已恢复的资料库","choose-library"]]){
    if(window.ipc)actions.append(button(name,async()=>{await reader.flush();window.ipc.postMessage(action);}));
  }
  if(window.ipc)actions.append(button("检查更新",()=>window.ipc.postMessage("update")),
    button("保存并退出问间",()=>window.wenjianClose(false),"quiet"));
  actions.append(button("给使用者的一封信",()=>letter()),element("p",{class:"muted"},"问间·Rust 0.2（57）"));
  dialog("设置",actions);
});
window.wenjianNativeBusy=()=>{
  const prior=modal.querySelector("[data-native-status]");
  if(modal.open&&!prior)modal.append(element("p",{role:"status",class:"native-status",data:{nativeStatus:""}}, "正在处理…"));
  if(!modal.open)tell("正在处理资料库…");
};
window.wenjianNativeResult=result=>{
  if(modal.open){
    modal.querySelector("[data-native-status]")?.remove();
    modal.querySelector(".remote-versions")?.remove();
    if(result?.versions?.length)modal.append(element("div",{class:"dialog-form remote-versions"},result.versions.map(v=>
      button((v.base?"本机对应 · ":"")+v.books+" 本书 · "+v.id.slice(0,8)+" · 下载副本",async()=>{
        await reader.flush();window.ipc.postMessage(JSON.stringify({operation:"pull_version",id:v.id}));
      }))));
    if(result?.error||result?.message)modal.append(element("p",{role:"status",class:"native-status",data:{nativeStatus:""}},result.error||result.message));
  }
  if(result?.error) tell(result.error,true);
  if(result?.message) tell(result.message);
  if(result?.book) void reader.open(result.book).catch(error=>tell(error.message,true));
};
window.wenjianPause=guard(async()=>{
  await pendingEditor?.flush();
  await reader.flush();
});
window.wenjianMobileBack=()=>{
  if(modal.open){requestModalClose();return true;}
  if(reader.back())return true;
  if(currentView!=="questions"){void navigate("questions").catch(error=>tell(error.message,true));return true;}
  return false;
};
window.wenjianClose=guard(async(hide)=>{
  await pendingEditor?.flush();
  await reader.flush();
  window.ipc?.postMessage(hide===true?"hide":"exit");
});
document.querySelector("#home").onclick=guard(()=>navigate("questions"));
for (const node of document.querySelectorAll("[data-view]")) node.onclick=guard(()=>navigate(node.dataset.view,true));

try {
  settings=await api("api/settings");
  reader.setColors(settings.colors,settings.palette);
  reader.allowOcr(settings.nativeOcr);
  if (settings.mobile) document.body.classList.add("mobile-app");
  await navigate("questions");
  if(!settings.letter) await letter(true);
} catch(error) {tell(error.message,true);}
