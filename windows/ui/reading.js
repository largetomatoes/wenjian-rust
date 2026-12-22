import {activeSection,openContents,pageIndex} from "./navigation.js";
const FORMAT = "\u001ewenjian-board-v1\n";
const token = index => `【摘录${index + 1}】`;
const quotePattern = /【摘录(\d+)】/g;

export function unpackBoard(body) {
  const citations = [];
  if (!body.startsWith(FORMAT)) return { text: body, citations };
  let text = "";
  for (const part of JSON.parse(body.slice(FORMAT.length))) {
    if (part.kind === "text") text += part.value;
    if (part.kind === "citation") {
      text += token(citations.length);
      citations.push(part.value);
    }
  }
  return { text, citations };
}

export function packBoard(text, citations) {
  if (!citations.length) return text;
  const parts = [];
  let end = 0;
  for (const match of text.matchAll(quotePattern)) {
    const item = citations[Number(match[1]) - 1];
    if (!item) continue;
    if (end < match.index) parts.push({kind:"text",value:text.slice(end,match.index)});
    parts.push({kind:"citation",value:item});
    end = match.index + match[0].length;
  }
  if (end < text.length) parts.push({kind:"text",value:text.slice(end)});
  return parts.some(x=>x.kind==="citation") ? FORMAT + JSON.stringify(parts) : text;
}

const waitFrame = () => new Promise(resolve => requestAnimationFrame(resolve));
const chapterPath = (book,page) => `chapter/${book}/${page}/text`;
let ocrQueue = Promise.resolve();
const prefersReducedMotion = matchMedia("(prefers-reduced-motion: reduce)");

export function createReader({api,change,element:el,tell,dialog,autosaver,mount,onExit,secondary=false}) {
  let book, viewport, canvas, folio, chapterMenu, pageInput, frame, board, boardSave, selected, annotationRail;
  let stage, positionSave, screenSize, marks = [], chapter, titleBar, pdf, textLeaf, wheelAt=0;
  let page=0, columns=1, spread=0, total=1, offset=0, pitch=1, generation=0;
  let gridNodes=[], pdfLeaves=[], continuous=null, pdfTask, resize, pdfZoom=1, lastResize="", layerNumber=0;
  let boardId=null, currentCitations=[], editor, noteTitle, stickyProcess=false, processSave;
  let pageMap=null, section=-1, folds=new Set(), pageMode="auto", typeSize=18;
  let resizeFrame, marginFrame, wires, readerScale, turnQueue=Promise.resolve(), boardGeneration=0;
  let activeColor=[0,0], palette=[], nativeOcr=false;
  const recognizedPages=new Map();
  let dragged=null, markTools, selectionTimer, selectionEvents, shelf, companion=null, rendering=Promise.resolve();

  function setColors(colors, swatches){activeColor=colors;palette=swatches;}
  function allowOcr(enabled){nativeOcr=enabled===true;}
  const safe=fn=>async event=>{
    try {await fn(event);} catch(error){tell(error.message,true);}
  };
  const button=(label,fn,css="")=>el("button",{class:css,onclick:safe(fn)},label);
  const styleColor=i=>{
    const value=(palette[i]?.[1]||0xecd37a).toString(16).padStart(6,"0");
    return `#${value}76`;
  };

  // Keep a citation response attached to its original note. Navigation waits
  // for in-flight edits, and the previous saver survives a failed switch.
  let boardTask=Promise.resolve();
  function boardAction(action){
    const owner=book;
    const next=boardTask.then(async()=>{
      if(!owner || book!==owner)return;
      const surface=board;
      surface.inert=true;
      try{return await action();}
      finally{surface.inert=false;}
    });
    boardTask=next.catch(()=>{});
    return next;
  }

  async function flush() {
    await boardTask;
    await positionSave?.flush();
    await boardSave?.flush();
    await processSave?.flush();
    await companion?.flush();
  }

  async function close() {
    if(!book)return;
    await flush();
    await companion?.close();
    companion=null;
    generation++;layerNumber++;boardGeneration++;
    cancelAnimationFrame(resizeFrame);cancelAnimationFrame(marginFrame);
    pageMap=null;section=-1;folds.clear();dragged=null;
    turnQueue=Promise.resolve();
    clearTimeout(selectionTimer);
    selectionEvents?.abort();
    resize?.disconnect();
    boardSave?.close(); positionSave?.close(); processSave?.close();
    boardSave=positionSave=processSave=null;
    continuous=null;
    for(const leaf of pdfLeaves)releaseLeaf(leaf);
    if(pdfTask) await pdfTask.destroy().catch(()=>{});
    pdfTask=pdf=book=chapter=selected=editor=null;
    boardId=null;
    marks=[];gridNodes=[];pdfLeaves=[];recognizedPages.clear();
  }

  async function open(id, anchor, forcePage) {
    if(book?.id===id&&anchor) {await go(anchor.page,anchor.start);return;}
    await close();
    const openAt=++generation;
    const [data, catalog]=await Promise.all([api(`api/book/${id}`),api("api/catalog")]);
    if(openAt!==generation)return;
    book=data;
    boardId=book.active_board??null;
    const isEpub=book.format==="epub";
    if(isEpub){
      void api("api/pages/"+id).then(data=>{
        if(openAt!==generation)return;
        pageMap=pageIndex(data);if(chapter)updateFolio();
      }).catch(()=>{if(openAt===generation && pageInput)pageInput.title="整书页码不可用，可按本章页码跳转";});
    }
    pdfZoom=1;
    spread=0;page=0;offset=0;selected=null;lastResize="";stickyProcess=false;
    const closeReading=button("退出阅读",onExit,"soft");
    const boardButton=button("写笔记",()=>toggleBoard(),"primary");
    boardButton.id="write-board";
    const process=button("过程笔记",()=>{stickyProcess=!stickyProcess; process.setAttribute("aria-pressed",stickyProcess); renderMargin();});
    process.id="process-toggle";
    const colors=button("颜色",()=>colorDialog(),"quiet");
    const compare=secondary?null:button("对照",()=>comparePicker(catalog),"quiet");
    const fold=button("‹ 书架",()=>{
      if(chapter&&book.format==="epub")rememberSelection();
      shelf.hidden=!shelf.hidden;
      fold.setAttribute("aria-expanded",String(!shelf.hidden));
    },"quiet");

    titleBar=el("div",{class:"reader-title"},el("div",{class:"actions"},colors,secondary?null:fold),el("strong",{},book.title),el("div",{class:"actions"},boardButton,process,compare,closeReading));
    const previous=button("←",()=>turn(-1),"quiet"), next=button("→",()=>turn(1),"quiet");
    previous.setAttribute("aria-label","上一页");next.setAttribute("aria-label","下一页");
    pageInput=el("input",{type:"text","aria-label":"输入页码",inputmode:"numeric",id:"page-number"});
    pageInput.onkeydown=safe(async event=>{
      if(event.key!=="Enter")return;
      const value=pageInput.value.trim();
      if(book.format==="pdf") {
        const target=Number(value)-1;
        if(!Number.isInteger(target)||target<0||target>=pdf.numPages)throw Error("页码超出这本书的范围。");
        await go(target,0);
      } else if(pageMap){
        const at=pageMap.target(value,page,offset);
        await go(at.chapter,at.offset);
      } else {
        const number=Number(value)-1;
        if(!Number.isInteger(number)||number<0||number>=total)throw Error("请输入本章范围内的页码。");
        await revealSpread(Math.floor(number/columns)*columns,true);
      }
      pageInput.blur();updateFolio();
    });
    const totalLabel=el("span",{class:"page-total",id:"page-total"});
    chapterMenu=button("目录",()=>openContents({entries:book.toc,index:section,folds,
      choose:item=>go(item.page,0,item.fragment).catch(error=>tell(error.message,true)),dialog,el,button}),"toc-button");
    chapterMenu.id="chapter-list";
    chapterMenu.setAttribute("aria-label","目录");
    const mode=el("select",{"aria-label":"页面布局"},[["auto","自动"],["single","单页"],["double","双页"]].map(
      ([value,title])=>el("option",{value},title)));
    if(!isEpub)mode.append(el("option",{value:"continuous"},"连续"));
    else if(pageMode==="continuous")pageMode="auto";
    mode.value=pageMode;
    mode.onchange=safe(async()=>{pageMode=mode.value;await rerender(true);});
    readerScale=el("select",{"aria-label":"正文字号"},[15,16,17,18,19,20,22,24,26,28].map(n=>el("option",{value:n},n+" 字号")));
    readerScale.value=String(typeSize);
    readerScale.onchange=safe(async()=>{typeSize=Number(readerScale.value);await rerender(true);});
    const addChapter=button("+ 章节",()=>chapterDialog(),"quiet");
    const zoom=el("select",{"aria-label":"PDF 缩放"},
      [[.85,"85%"],[1,"适合宽度"],[1.2,"120%"],[1.5,"150%"]].map(([v,t])=>el("option",{value:v},t)));
    zoom.value="1";
    zoom.onchange=safe(async()=>{pdfZoom=Number(zoom.value);await rerender(true);});
    folio=el("footer",{class:"folio",id:"folio"});
    annotationRail=el("aside",{class:"process-rail","aria-label":"过程笔记",hidden:true});
    canvas=el("div",{class:"reader-sheet"});
    viewport=el("div",{class:"reader-viewport",tabindex:"0","aria-label":"书页"},canvas);
    markTools=el("div",{class:"selection-tools",hidden:true});
    wires=document.createElementNS("http://www.w3.org/2000/svg","svg");
    wires.setAttribute("class","note-lines");wires.setAttribute("aria-hidden","true");
    stage=el("div",{class:"reader-stage"},viewport,annotationRail,wires,markTools);
    annotationRail.onscroll=queueWires;
    viewport.onscroll=scheduleScroll;
    const arrows=el("div",{class:"page-arrows"},
      button("‹",()=>turn(-1),"page-edge prev"),
      button("›",()=>turn(1),"page-edge next"));
    arrows.children[0].setAttribute("aria-label","页边上一页");
    arrows.children[1].setAttribute("aria-label","页边下一页");
    stage.append(arrows);
    const bar=el("div",{class:"reader-nav"},previous,pageInput,totalLabel,next,chapterMenu,
      mode,isEpub?readerScale:zoom,isEpub?null:addChapter);
    const phone=document.body.classList.contains("mobile-app") && matchMedia("(max-width:720px)").matches;
    shelf=el("aside",{class:"reading-shelf",hidden:secondary||phone});
    fold.setAttribute("aria-expanded",String(!shelf.hidden));
    buildShelf(catalog);
    board=el("aside",{class:"board",hidden:true,"aria-label":"笔记板"});
    frame=el("div",{class:"reading-frame"},shelf,el("section",{class:"reading-column"},titleBar,bar,stage,folio),board);
    mount.replaceChildren(frame);
    positionSave=autosaver(()=>({book:id,page,offset}),data=>change("position",data));
    frame.onkeydown=safe(async e=>{
      if(e.altKey||e.ctrlKey||e.metaKey||e.shiftKey||e.target.matches("input,textarea,select,[contenteditable='true']")||document.querySelector("dialog[open]"))return;
      const directions={ArrowLeft:-1,ArrowRight:1,PageUp:-1,PageDown:1};
      if(directions[e.key]){e.preventDefault();await turn(directions[e.key]);}
      if(e.key==="Escape"){hideSelection();markTools.hidden=true;}
    });
    let swipe;
    viewport.addEventListener("touchstart",event=>{
      swipe=null;
      if(book?.format==="epub" && event.touches.length===1 && getSelection().isCollapsed){
        const t=event.touches[0];
        swipe={x:t.clientX,y:t.clientY,time:performance.now()};
      }
    },{passive:true});
    viewport.addEventListener("touchend",safe(async event=>{
      if(!swipe || event.changedTouches.length!==1 || !getSelection().isCollapsed)return;
      const {clientX:x,clientY:y}=event.changedTouches[0];
      const dx=x-swipe.x,dy=y-swipe.y;
      if(performance.now()-swipe.time<500 && Math.abs(dx)>=55 && Math.abs(dx)>Math.abs(dy)*1.7){
        await turn(dx>0?-1:1);
      }
      swipe=null;
    }),{passive:true});
    viewport.addEventListener("wheel",safe(async e=>{
      if(book?.format!=="epub"||e.ctrlKey||e.buttons||Math.abs(e.deltaX)<Math.abs(e.deltaY)||Math.abs(e.deltaX)<12)return;
      e.preventDefault();
      const stamp=performance.now();
      if(stamp-wheelAt<230){wheelAt=stamp;return;}
      wheelAt=stamp;await turn(Math.sign(e.deltaX));
    }),{passive:false});
    viewport.addEventListener("pointerup",event=>{
      clearTimeout(selectionTimer);
      if(event.button===0)selectionTimer=setTimeout(()=>showSelection(event),0);
    });
    viewport.addEventListener("keyup",event=>{if(event.shiftKey)showSelection(event);});
    if(document.body.classList.contains("mobile-app")){
      selectionEvents=new AbortController();
      document.addEventListener("selectionchange",()=>{
        const selection=getSelection();
        if(!selection?.anchorNode||selection.isCollapsed||!viewport.contains(selection.anchorNode))return;
        clearTimeout(selectionTimer);
        selectionTimer=setTimeout(()=>showSelection({}),110);
      },{signal:selectionEvents.signal});
    }

    viewport.addEventListener("dragstart",event=>{
      if(!board.hidden&&selected){
        dragged=structuredClone(selected);
        event.dataTransfer.setData("text/plain",selected.quote);
        event.dataTransfer.effectAllowed="copy";
      }
    });
    viewport.addEventListener("dragend",()=>{dragged=null;});
    if(book.format==="pdf"){
      const pdfjs=await import("./pdf/build/pdf.mjs");
      if(openAt!==generation)return;
      pdfjs.GlobalWorkerOptions.workerSrc=new URL("./pdf/build/pdf.worker.mjs",location.href).href;
      const assets=new URL("./pdf/",location.href);
      pdfTask=pdfjs.getDocument({url:`file/${id}`, cMapUrl:new URL("cmaps/",assets).href,cMapPacked:true,
        standardFontDataUrl:new URL("standard_fonts/",assets).href,wasmUrl:new URL("wasm/",assets).href,
        isEvalSupported:false,enableXfa:false,disableAutoFetch:true});
      pdf=await pdfTask.promise;
      book.pdfjs=pdfjs;
    }
    await go(anchor?.page??forcePage??book.page,anchor?.start??book.offset);
    if(openAt!==generation||!book)return;
    if(!secondary)await change("remember_book",{book:id}).catch(()=>tell("暂时无法记住最近阅读的书籍。"));
    if(openAt!==generation||!book)return;
    if(anchor && book.format==="epub")locateQuote(anchor);
    const owner=book?.id;
    resize=new ResizeObserver(()=>{
      cancelAnimationFrame(resizeFrame);
      resizeFrame=requestAnimationFrame(()=>{if(book?.id===owner)void rerender(false).catch(error=>tell(error.message,true));});
    });
    resize.observe(viewport);
    viewport.focus({preventScroll:true});
    if(isEpub)document.fonts.ready.then(()=>{if(openAt===generation&&chapter)void rerender(true).catch(e=>tell(e.message,true));});
  }

  function buildShelf(catalog){
    const search=el("input",{placeholder:"搜索书名或作者","aria-label":"搜索书架"});
    const folders=el("select",{"aria-label":"书架文件夹"},el("option",{value:""},"全部图书"),
      catalog.folders.map(f=>el("option",{value:f.id},f.name)));
    const list=el("div",{class:"shelf-list"});
    function filtered() {
      const query=search.value.trim().toLocaleLowerCase();
      list.replaceChildren(...catalog.books.filter(item=>(!folders.value||Number(folders.value)===item.folder)
        && `${item.title} ${item.author}`.toLocaleLowerCase().includes(query)).map(item=>{
        const node=button("",()=>open(item.id),"shelf-book");
        node.setAttribute("aria-current",String(book.id===item.id));
        node.append(el("small",{},item.format.toUpperCase(),item.finished?" · ✓":""),el("strong",{},item.title),el("span",{},item.author||"作者未填写"));
        return node;
      }));
    }
    search.oninput=folders.onchange=filtered;
    shelf.replaceChildren(el("h2",{},"读书"),search,folders,list);
    filtered();
  }

  function colorDialog(){
    const contents=el("div",{class:"dialog-form"});
    for(const [side,title] of ["普通高亮","过程笔记"].entries()){
      const choices=el("div",{class:"swatches"});
      for(const [index,[name,rgb]] of palette.entries()){
        const dot=button(activeColor[side]===index?"✓":"",async()=>{
          await change("color",{color:index,process:side===1});activeColor[side]=index;dialogClose();
        });
        dot.style.background=`#${rgb.toString(16).padStart(6,"0")}`;
        dot.setAttribute("aria-label",`${title} · ${name}`);
        choices.append(dot);
      }
      contents.append(el("strong",{},title),choices);
    }
    dialog("高亮颜色",contents);
  }
  const dialogClose=()=>document.querySelector("dialog").close();

  function initToc(){
    const entries=book.toc||[];
    section=activeSection(entries,page,chapter?.fragments,offset);
    chapterMenu.disabled=!entries.length;
    chapterMenu.textContent=entries[section]?.title||"目录";
    chapterMenu.title=chapterMenu.textContent;
  }

  async function go(index, anchor=0, fragment, last=false) {
    if(!book)return;
    const owner=book.id;
    const run=continuous&&book.format==="pdf"?layerNumber:++layerNumber;
    hideSelection();
    if(book.format==="epub") {
      let requested=Math.max(0,Math.min(book.entries-1,index));
      const id=book.id;
      let skipped=0;
      while(!chapter||page!==requested) {
        if(++skipped>32)throw Error("连续空白章节过多，请用目录选择正文。");
        const chapterData=await api(chapterPath(id,requested));
        if(run!==layerNumber||book?.id!==id)return;
        if(chapterData.empty){
          requested+=last?-1:1;
          if(requested<0||requested>=book.entries){
            if(chapter)return;
            if(!last)return go(index-1,0,null,true);
            throw Error("此书没有可显示的页面。");
          }
          fragment=null;anchor=0;continue;
        }
        const allMarks=await api("api/marks/"+id+"/"+requested);
        if(run!==layerNumber||book?.id!==id)return;
        chapter=chapterData; marks=allMarks; page=requested;
        setEpubText();
      }
      offset=last?Math.max(0,chapter.text.length-1):Math.max(0,Math.min(chapter.text.length,chapter.fragments?.[fragment]??anchor));
      if(offset>0 && /[\uDC00-\uDFFF]/.test(chapter.text[offset]||""))offset--;
      layoutEpub(offset);
    } else {
      page=Math.max(0,Math.min(pdf.numPages-1,index));
      offset=0;
      if(continuous && pageMode==="continuous"){
        continuous.layer=layerNumber;
        viewport.scrollTop=continuous.rows[page].offsetTop;
        continuous.first=-1;
        await refreshWindow(continuous);
      }else await layoutPdf();
      if(book?.id!==owner)return;
    }
    initToc();
    positionSave?.touch();
    updateFolio();
    renderMargin();
  }

  function rememberSelection(){
    if(selected&&selected.page===page&&book?.format==="epub")offset=selected.start;
  }

  function setEpubText(){
    textLeaf=el("article",{class:"epub-text","aria-label":"EPUB 正文"});
    canvas.replaceChildren(textLeaf);
    const starts=new Map(),ends=new Map();
    const boundaries=new Set([0,chapter.text.length]);
    const push=(map,at,value)=>{const list=map.get(at)||[];list.push(value);map.set(at,list);};
    const segments=[];
    chapter.runs.forEach(r=>{if(r.style!=="text")segments.push({...r,key:`style-${r.style}`});});
    marks.forEach(m=>{const a=m.anchor;if(chapter.text.slice(a.start,a.start+a.len)===a.quote)segments.push({...a,mark:m,key:`mark-${m.id}`});});
    for(const value of [...chapter.images,...chapter.notes]){boundaries.add(value.start);boundaries.add(value.start+value.len);}
    for(const item of segments){
      boundaries.add(item.start);boundaries.add(item.start+item.len);
      push(starts,item.start,item);push(ends,item.start+item.len,item);
    }
    const active=new Set(), images=new Map(chapter.images.map(i=>[i.start,i])), notes=new Map(chapter.notes.map(n=>[n.start,n]));
    const positions=[...boundaries].filter(v=>v<=chapter.text.length).sort((a,b)=>a-b);
    gridNodes=[];
    let skip=-1;
    for(let i=0;i<positions.length-1;i++){
      const start=positions[i],end=positions[i+1];
      for(const item of ends.get(start)||[])active.delete(item);
      for(const item of starts.get(start)||[])active.add(item);
      if(start<skip)continue;
      const image=images.get(start),note=notes.get(start);
      if(image||note){
        const item=image||note;
        const piece=el("span",{data:{offset:start},class:image?"book-illustration":"epub-footnote"});
        if(image)piece.append(el("img",{onload:()=>{if(piece.isConnected)void rerender(true).catch(e=>tell(e.message,true));},src:`image/${book.id}/${page}/${image.id}`,alt:image.label,draggable:"false"}));
        else {piece.textContent="⁕";piece.title=note.text;}
        textLeaf.append(piece);
        gridNodes.push({start,end:start+item.len,element:piece,node:null});
        skip=start+item.len;
        continue;
      }
      const styles=[...active].filter(item=>!item.mark).map(item=>item.style);
      const mark=[...active].filter(item=>item.mark).at(-1)?.mark;
      const piece=el("span",{class:styles.join(" "),data:{offset:start}},chapter.text.slice(start,end));
      if(mark){piece.style.backgroundColor=styleColor(mark.color);piece.dataset.mark=mark.id;}
      textLeaf.append(piece);
      gridNodes.push({start,end,element:piece,node:piece.firstChild});
    }
  }

  function computeColumns() {
    const width=viewport.clientWidth;
    if(pageMode==="single")return 1;
    if(pageMode==="double")return width>=600?2:1;
    const threshold=document.body.classList.contains("mobile-app")?800:940;
    return width >= threshold ? 2 : 1;
  }

  function layoutEpub(at, animate=false) {
    viewport.classList.remove("pdf-mode");
    canvas.className="reader-sheet epub-sheet";
    if(!viewport.clientWidth||!viewport.clientHeight)return;
    const width=Math.max(110,viewport.clientWidth-(viewport.clientWidth<550?10:42));
    const height=Math.max(86,viewport.clientHeight-20);
    textLeaf.style.fontSize=typeSize+"px";
    textLeaf.getAnimations().forEach(animation=>animation.cancel());
    canvas.scrollLeft=0;viewport.scrollLeft=0;
    const imageOnly=chapter.images.length===1&&chapter.text.replace(/〔图片[^〕]*〕/g,"").trim()==="";
    columns=imageOnly?1:computeColumns();
    const sheetWidth=Math.min(width,columns===2?1160:680);
    const leafWidth=Math.floor(sheetWidth/columns);
    const margin=Math.max(10,Math.round(leafWidth*(leafWidth<420?.065:.092)));
    const inset=Math.max(5,Math.min(32,Math.floor(height*.055)));
    canvas.style.paddingBlock=inset+"px";
    const textWidth=Math.max(80,leafWidth-margin*2);
    const gap=margin*2;
    pitch=textWidth+gap;
    canvas.style.width=`${leafWidth*columns}px`;
    canvas.style.height=`${height}px`;
    canvas.style.setProperty("--paper-margin",`${margin}px`);
    canvas.classList.toggle("spread",columns===2);
    textLeaf.style.setProperty("--leaf-width",`${textWidth}px`);
    textLeaf.style.setProperty("--leaf-gap",`${gap}px`);
    textLeaf.style.setProperty("--leaf-height",`${Math.max(48,height-2*inset)}px`);
    screenSize=textWidth*columns+gap*(columns-1);
    textLeaf.parentNode.style.setProperty("--text-width",`${screenSize}px`);
    const measured=Math.max(1,Math.ceil((textLeaf.scrollWidth-textWidth-1)/pitch)+1);
    total=measured;
    // WebKit may include a trailing empty column after the last block.
    const lastNode=gridNodes.at(-1);
    if(lastNode && measured>1)total=Math.min(measured,columnForOffset(Math.max(0,lastNode.end-1))+1);
    const end=Math.min(at,Math.max(0,chapter.text.length-1));
    const column=columnForOffset(end);
    spread=Math.floor(column/columns)*columns;
    moveSheet(animate);
    lastResize=`${viewport.clientWidth}:${viewport.clientHeight}`;
  }

  function columnForOffset(at){
    if(!gridNodes.length)return 0;
    let low=0,high=gridNodes.length;
    while(low+1<high){
      const mid=(low+high)>>1;
      if(gridNodes[mid].start<=at)low=mid;else high=mid;
    }
    const piece=gridNodes[low];
    let rect=piece.element.getBoundingClientRect();
    if(piece.node&&piece.node.length){
      const range=new Range();
      const local=Math.max(0,Math.min(at-piece.start,piece.node.length-1));
      range.setStart(piece.node,local);range.setEnd(piece.node,local+1);
      rect=range.getClientRects()[0]||rect;
    }
    const x=rect.left-textLeaf.getBoundingClientRect().left;
    return Math.max(0,Math.min(total-1,Math.floor((x+3)/pitch)));
  }

  function offsetOfColumn(index){
    if(index<=0)return 0;
    let low=0,high=chapter.text.length;
    while(low<high){
      const mid=Math.floor((low+high)/2);
      if(columnForOffset(mid)<index)low=mid+1;else high=mid;
    }
    // Never keep half of a supplementary character as a location.
    return low>0&&/[\uDC00-\uDFFF]/.test(chapter.text[low]||"")?low-1:low;
  }

  function moveSheet(animate){
    const transforms=`translate3d(${-spread*pitch}px,0,0)`;
    textLeaf.getAnimations().forEach(animation=>animation.cancel());
    const was=textLeaf.style.transform;
    textLeaf.style.transform=transforms;
    if(animate&&!prefersReducedMotion.matches&&was&&Math.abs(spread)<=total)
      textLeaf.animate([{transform:was},{transform:transforms}],{duration:155,easing:"ease-out"});
  }

  async function revealSpread(index, animate) {
    spread=Math.max(0,Math.min(Math.floor((total-1)/columns)*columns,index));
    offset=offsetOfColumn(spread);
    moveSheet(animate);
    positionSave?.touch();
    updateFolio();
    renderMargin();
  }

  function turn(step){
    const current=generation;
    const task=turnQueue.then(()=>{if(current===generation)return performTurn(step);});
    turnQueue=task.catch(()=>{});
    return task;
  }
  async function performTurn(step) {
    if(!book)return;
    hideSelection();
    if(book.format==="epub") {
      const next=spread+step*columns;
      if(next>=0&&next<total)await revealSpread(next,true);
      else if(page+step>=0&&page+step<book.entries)await go(page+step,0,null,step<0);
    } else if(pdf){
      const next=(columns===2?page-page%2:page)+step*columns;
      if(next>=0&&next<pdf.numPages)await go(next,0);
    }
  }

  function updateFolio(){
    if(!book)return;
    initToc();
    const visible=book.format==="epub"?Math.min(total,spread+columns):Math.min(pdf.numPages,page+columns);
    const first=book.format==="epub"?spread+1:(continuous?page+1:pdfLeaves[0]?.index+1||page+1);
    const count=book.format==="epub"?total:pdf.numPages;
    if(document.activeElement!==pageInput)pageInput.value=String(first);
    frame.querySelector("#page-total").textContent=`/ ${count}`;
    if(book.format==="epub"){
      const printed=chapter.pageBreaks.filter(([,at])=>at<=offset).at(-1)?.[0];
      const percentage=Math.floor(((page+(total>1?spread/total:0))/book.entries)*100);
      if(pageMap){
        const label=pageMap.at(page,offset);
        if(document.activeElement!==pageInput)pageInput.value=label;
        pageInput.inputMode=pageMap.printed?"text":"numeric";
        pageInput.title=pageMap.printed?"输入原书页码":"输入全书估算页码";
        frame.querySelector("#page-total").textContent="/ "+pageMap.total;
        const end=visible>=total?chapter.text.length-1:offsetOfColumn(visible)-1;
        const right=pageMap.at(page,Math.max(offset,end));
        const range=label&&label!==right?label+"–"+right:label;
        folio.textContent=(book.toc?.[section]?.title||"EPUB")+"　·　"+(range?(pageMap.printed?"原书第 ":"约第 ")+range+" 页":"卷首");
        return;
      }
      const title=book.toc?.[section]?.title;
      folio.textContent=printed?`原书第 ${printed} 页`:`${title||"EPUB"} · ${first===visible?first:`${first}–${visible}`} / ${count} · 约 ${percentage}%`;
    } else folio.textContent=`${first===visible?first:`${first}–${visible}`} / ${count}`;
  }

  async function rerender(force){
    if(!book||frame?.isConnected===false)return;
    const size=`${viewport.clientWidth}:${viewport.clientHeight}`;
    if(!force&&lastResize===size)return;
    const id=book.id,owner=generation;
    rendering=rendering.catch(()=>{}).then(async()=>{
      if(book?.id!==id||owner!==generation)return;
      if(book.format==="epub"&&chapter){
        rememberSelection();layoutEpub(offset);updateFolio();renderMargin();
        if(selected&&!markTools.hidden){
          const range=getSelection();
          if(range?.rangeCount && viewport.contains(range.anchorNode))showMarkTools(range.getRangeAt(0).getBoundingClientRect(),marks.find(m=>m.anchor.start===selected.start&&m.anchor.len===selected.len));
          else markTools.hidden=true;
        }
      } else if(pdf) {
        await layoutPdf(true);if(book&&generation===owner){updateFolio();renderMargin();}
      }
    });
    await rendering;
  }

  function releaseLeaf(leaf){
    leaf.renderTask.cancel();
    leaf.textTask.cancel();
    leaf.paper.remove();
    const bitmap=leaf.paper.querySelector("canvas");
    leaf.renderTask.promise.catch(()=>{}).then(()=>{
      if(bitmap)bitmap.width=bitmap.height=0;
      leaf.source.cleanup();
    });
  }

  function pdfPosition(){
    const row=continuous?.rows[page];
    if(!row||!row.offsetHeight)return 0;
    return Math.max(0,Math.min(.99,(viewport.scrollTop-row.offsetTop)/row.offsetHeight));
  }

  function scheduleScroll(){
    queueWires();
    if(!continuous||continuous.frame)return;
    const lane=continuous;
    lane.frame=requestAnimationFrame(()=>{
      lane.frame=0;
      if(lane!==continuous || lane.layer!==layerNumber)return;
      const {rows}=lane;
      const here=viewport.scrollTop+Math.min(60,viewport.clientHeight*.2);
      let lo=0,hi=rows.length;
      while(lo<hi){
        const mid=(lo+hi)>>>1;
        if(rows[mid].offsetTop<=here)lo=mid+1;else hi=mid;
      }
      const current=Math.max(0,lo-1);
      if(current!==page){
        page=current;offset=0;positionSave?.touch();updateFolio();
        markTools.hidden=true;selected=null;
      }
      void refreshWindow(lane).catch(error=>tell(error.message,true));
    });
  }
  async function refreshWindow(lane){
    if(lane!==continuous||lane.layer!==layerNumber)return;
    const first=Math.max(0,page-1),last=Math.min(lane.rows.length-1,page+2);
    if(lane.first===first&&lane.last===last)return;
    lane.first=first;lane.last=last;
    for(const item of pdfLeaves.filter(leaf=>leaf.index<first||leaf.index>last))releaseLeaf(item);
    pdfLeaves=pdfLeaves.filter(leaf=>leaf.index>=first&&leaf.index<=last);
    const wanted=[page,page+1,page-1,page+2].filter(index=>index>=first && index<=last);
    for(const index of wanted){
      if(lane!==continuous || lane.layer!==layerNumber || lane.first!==first || lane.last!==last)return;
      if(lane.loading.has(index)||pdfLeaves.some(l=>l.index===index))continue;
      lane.loading.add(index);
      try{
        await drawPdfPage(index,lane.width,lane.layer,lane);
      }finally{lane.loading.delete(index);}
    }
    if(lane===continuous)renderMargin();
  }

  async function layoutPdf(preserve=false){
    const saved=preserve?pdfPosition():0;
    const previous=viewport.scrollLeft;
    const layer=++layerNumber;
    continuous=null;
    for(const leaf of pdfLeaves)releaseLeaf(leaf);
    pdfLeaves=[];
    viewport.classList.add("pdf-mode");
    const flowing=pageMode==="continuous";
    canvas.className="reader-sheet pdf-sheets"+(flowing?" scroll-pages":"");
    canvas.removeAttribute("style");
    columns=flowing?1:computeColumns();
    const start=columns===2?page-page%2:page;
    const maxPage=Math.min(pdf.numPages,start+columns);
    const width=Math.max(120,(viewport.clientWidth-(viewport.clientWidth<550?18:56)-(columns-1)*14)/columns);
    canvas.replaceChildren();
    lastResize=viewport.clientWidth+":"+viewport.clientHeight;
    if(flowing){
      const first=await pdf.getPage(page+1);
      if(layer!==layerNumber||!book)return;
      const natural=first.getViewport({scale:1});
      const height=natural.height*Math.min(width/natural.width,1.65)*pdfZoom;
      const rows=[];
      const batch=document.createDocumentFragment();
      for(let i=0;i<pdf.numPages;i++){
        const row=el("div",{class:"pdf-slot"});
        row.style.height=height+"px";
        batch.append(row);rows.push(row);
      }
      canvas.append(batch);
      const lane=continuous={layer,rows,width,loading:new Set()};
      viewport.scrollTop=rows[page].offsetTop+saved*height;
      await refreshWindow(lane);
    }else{
      for(let index=start;index<maxPage;index++){
        await drawPdfPage(index,width,layer,null);
        if(layer!==layerNumber)return;
      }
    }
    if(layer===layerNumber)viewport.scrollLeft=previous;
  }

  async function drawPdfPage(index,width,layer,lane){
      const source=await pdf.getPage(index+1);
      if(layer!==layerNumber||!book || (lane && (index<lane.first||index>lane.last)))return;
      const natural=source.getViewport({scale:1});
      const view=source.getViewport({scale:Math.min(width/natural.width,1.65)*pdfZoom});
      const ratio=Math.min(devicePixelRatio||1,2,Math.sqrt((lane?3_200_000:6_000_000)/(view.width*view.height)),8192/view.width,8192/view.height);
      const paper=el("section",{class:"pdf-page",data:{page:index}, "aria-label":`PDF 第 ${index+1} 页`});
      paper.style.width=`${view.width}px`;paper.style.height=`${view.height}px`;
      paper.style.setProperty("--scale-factor",view.scale);
      paper.style.setProperty("--total-scale-factor",view.scale);
      const bitmap=el("canvas",{width:Math.ceil(view.width*ratio),height:Math.ceil(view.height*ratio)});
      const text=el("div",{class:"textLayer"});
      const highlights=el("div",{class:"pdf-highlights"});
      paper.append(bitmap,highlights,text);

      const renderTask=source.render({canvas:bitmap,canvasContext:bitmap.getContext("2d"),viewport:view,transform:ratio===1?null:[ratio,0,0,ratio,0,0]});
      const textTask=new book.pdfjs.TextLayer({textContentSource:source.streamTextContent(),container:text,viewport:view});
      const leaf={index,view,paper,text,highlights,renderTask,textTask,marks:[],source};
      pdfLeaves.push(leaf);
      if(lane){
        const row=lane.rows[index];
        const old=lane.rows[page]?.offsetTop||0;
        row.style.height=view.height+"px";row.replaceChildren(paper);
        const shift=(lane.rows[page]?.offsetTop||0)-old;
        if(shift)viewport.scrollTop+=shift;
      }else canvas.append(paper);

      const sourceId=book.id;
      void renderTask.promise.catch(error=>{if(error.name!=="RenderingCancelledException"&&layer===layerNumber)tell(error.message,true);});
      void textTask.render().then(()=>{
        if(nativeOcr && paper.isConnected && !text.textContent.trim()){
          ocrQueue=ocrQueue.catch(()=>{}).then(()=>recognizePage(leaf,bitmap,layer,sourceId));
          void ocrQueue.catch(error=>{
            if(layer===layerNumber && book?.id===sourceId && error.name!=="RenderingCancelledException")tell(error.message,true);
          });
        }
      }).catch(error=>{if(error.name!=="AbortException"&&layer===layerNumber)tell(error.message,true);});
      leaf.marks=await api(`api/marks/${sourceId}/${index}`);
      if(!paper.isConnected||layer!==layerNumber||book?.id!==sourceId)return;
      paintPdf(leaf);
      if(lane && stickyProcess && paper.isConnected)renderMargin();
  }

  async function recognizePage(leaf, bitmap, layer, sourceId) {
    if(!leaf.paper.isConnected || layer!==layerNumber || book?.id!==sourceId)return;
    let lines=recognizedPages.get(leaf.index);
    if(!lines){
      await leaf.renderTask.promise;
      if(!leaf.paper.isConnected || layer!==layerNumber || book?.id!==sourceId)return;
      const image=document.createElement("canvas");
      const scale=Math.min(1,2400/Math.max(bitmap.width,bitmap.height));
      image.width=Math.max(1,Math.floor(bitmap.width*scale));
      image.height=Math.max(1,Math.floor(bitmap.height*scale));
      const context=image.getContext("2d");
      context.fillStyle="#ffffff";
      context.fillRect(0,0,image.width,image.height);
      context.drawImage(bitmap,0,0,image.width,image.height);
      const png=await new Promise(resolve=>image.toBlob(resolve,"image/png"));
      if(!png || layer!==layerNumber || book?.id!==sourceId)return;
      lines=await api("api/recognize-pdf",{method:"POST",headers:{"X-Wenjian-Request":"1","Content-Type":"image/png"},body:png});
      if(!leaf.paper.isConnected||book?.id!==sourceId)return;
      if(recognizedPages.size>=8)recognizedPages.delete(recognizedPages.keys().next().value);
      recognizedPages.set(leaf.index,lines);
    }
    if(!leaf.paper.isConnected || layer!==layerNumber || book?.id!==sourceId || !lines.length || viewport.contains(getSelection().anchorNode))return;
    leaf.text.classList.add("ocr-text");
    const probe=document.createElement("canvas").getContext("2d");
    const han=/\p{Script=Han}/u;
    leaf.text.replaceChildren(...lines.map(line=>{
      return fillLine(el("div",{class:"ocr-line"}),line);
    }));
    function fillLine(row,line){
      line.forEach((word,index)=>{
        const text=word.text;
        const trailing=index+1<line.length && !(han.test(text.at(-1)) && han.test(line[index+1].text[0]))?" ":"";
        const item=el("span",{},text+trailing);
        const size=Math.max(2,word.height*leaf.view.height);
        probe.font=`${size}px sans-serif`;
        const measured=probe.measureText(text).width;
        const stretch=measured>0?word.width*leaf.view.width/measured:1;
        Object.assign(item.style,{left:`${word.x*100}%`,top:`${word.y*100}%`,fontSize:`${size}px`,lineHeight:"1",transform:`scaleX(${stretch})`});
        row.append(item);
      });
      return row;
    }
  }

  function paintPdf(leaf){
    leaf.highlights.replaceChildren(...leaf.marks.flatMap(mark=>mark.anchor.rects.map(rect=>{
      const view=leaf.view.convertToViewportRectangle([rect.x,rect.y,rect.x+rect.width,rect.y+rect.height]);
      const shape=el("span",{data:{mark:mark.id}});
      Object.assign(shape.style,{left:`${Math.min(view[0],view[2])}px`,top:`${Math.min(view[1],view[3])}px`,
        width:`${Math.abs(view[0]-view[2])}px`,height:`${Math.abs(view[1]-view[3])}px`,backgroundColor:styleColor(mark.color)});
      return shape;
    })));
  }

  function chapterDialog(){
    const field=el("input",{placeholder:"章节名","aria-label":"章节名"});
    dialog("记录 PDF 章节",el("div",{class:"dialog-form"},field,
      button("保存",async()=>{
        await change("pdf_chapter",{book:book.id,page,total:pdf.numPages,title:field.value});
        book.toc=(await api(`api/book/${book.id}`)).toc;
        initToc();dialogClose();
      },"primary")));
    field.focus();
  }

  function selectionAnchor(selection){
    if(!selection.rangeCount||selection.isCollapsed)return null;
    const range=selection.getRangeAt(0);
    if(!viewport.contains(range.commonAncestorContainer))return null;
    if(book.format==="epub"){
      const at=(container,index)=>{
        const span=(container.nodeType===Node.TEXT_NODE?container.parentElement:container).closest("[data-offset]");
        if(!span)return null;
        const limit=new Range();limit.selectNodeContents(span);limit.setEnd(container,index);
        return Number(span.dataset.offset)+limit.toString().length;
      };
      const start=at(range.startContainer,range.startOffset),end=at(range.endContainer,range.endOffset);
      if(start==null||end==null||end<=start)return null;
      const quote=chapter.text.slice(start,end);
      return quote.trim()?{page,start,len:end-start,quote,rects:[]}:null;
    }
    const leaf=pdfLeaves.find(l=>l.text.contains(range.startContainer)&&l.text.contains(range.endContainer));
    const quote=selection.toString().trim();
    if(!leaf||!quote)return null;
    const draw=leaf.paper.getBoundingClientRect();
    const rects=[];
    for(const hit of range.getClientRects()){
      if(hit.width<=1||hit.height<=1)continue;
      const a=leaf.view.convertToPdfPoint(hit.left-draw.left,hit.top-draw.top);
      const b=leaf.view.convertToPdfPoint(hit.right-draw.left,hit.bottom-draw.top);
      rects.push({x:Math.min(a[0],b[0]),y:Math.min(a[1],b[1]),width:Math.abs(a[0]-b[0]),height:Math.abs(a[1]-b[1])});
    }
    return rects.length?{page:leaf.index,start:0,len:quote.length,quote,rects}:null;
  }

  function showSelection(event){
    if(!book)return;
    const selection=window.getSelection();
    const anchor=selectionAnchor(selection);
    if(!anchor){
      const mark=existingMark(event);
      if(mark){selectMark(mark,event);return;}
      selected=null;markTools.hidden=true;return;
    }
    selected=anchor;
    if(book.format==="epub")offset=anchor.start;
    const point=selection.getRangeAt(0).getBoundingClientRect();
    showMarkTools(point);
  }

  function existingMark(event){
    if(book.format==="epub"){
      const token=event.target?.closest?.("[data-mark]");
      return marks.find(m=>m.id===Number(token?.dataset.mark));
    }
    const leaf=pdfLeaves.find(l=>l.paper.contains(event.target));
    if(!leaf)return null;
    for(const span of leaf.highlights.children){
      const r=span.getBoundingClientRect();
      if(event.clientX>=r.left&&event.clientX<=r.right&&event.clientY>=r.top&&event.clientY<=r.bottom)
        return leaf.marks.find(m=>m.id===Number(span.dataset.mark));
    }
    return null;
  }

  function selectMark(mark,event){
    selected=mark.anchor;
    if(book.format==="epub")locateQuote(mark.anchor,false);
    showMarkTools({right:event.clientX,top:event.clientY,bottom:event.clientY},mark);
  }

  function locateQuote(anchor, scroll=true){
    if(!chapter||chapter.text.slice(anchor.start,anchor.start+anchor.len)!==anchor.quote)return;
    if(scroll){offset=anchor.start;layoutEpub(offset);updateFolio();positionSave?.touch();renderMargin();}
    const first=gridNodes.find(x=>x.node&&x.start<=anchor.start&&x.end>anchor.start);
    const last=gridNodes.find(x=>x.node&&x.start<anchor.start+anchor.len&&x.end>=anchor.start+anchor.len);
    if(!first||!last)return;
    const range=new Range();
    range.setStart(first.node,anchor.start-first.start);
    range.setEnd(last.node,anchor.start+anchor.len-last.start);
    const selection=window.getSelection();
    selection.removeAllRanges();selection.addRange(range);
  }

  function showMarkTools(point,mark){
    const anchor=structuredClone(selected);
    const root=stage.getBoundingClientRect();
    const ordinary=button("高亮",async()=>{const result=await change("highlight",{book:book.id,anchor,color:activeColor[0]});applyMark(result);hideSelection();});
    markTools.replaceChildren(...(mark?.note?[]:[ordinary]),button(mark?.note&&!mark.external?"编辑过程笔记":"过程笔记",()=>processEditor(anchor,mark)),
      button("引用到笔记",()=>addCitation(anchor)));
    markTools.hidden=false;
    markTools.style.left=`${Math.max(8,Math.min(stage.clientWidth-markTools.offsetWidth-8,point.right-root.left-markTools.offsetWidth))}px`;
    markTools.style.top=`${point.top-root.top>49?point.top-root.top-43:Math.min(stage.clientHeight-42,point.bottom-root.top+8)}px`;
  }

  function hideSelection() {
    selected=null;
    if(markTools)markTools.hidden=true;
    const selection=window.getSelection();
    if(selection?.anchorNode&&viewport?.contains(selection.anchorNode))selection.removeAllRanges();
  }

  function applyMark(mark) {
    if(book.format==="epub"){
      marks.push(mark);
      setEpubText();
      layoutEpub(offset);
    } else {
      const leaf=pdfLeaves.find(p=>p.index===mark.anchor.page);
      if(leaf){leaf.marks.push(mark);paintPdf(leaf);}
    }
    renderMargin();
  }

  async function resumeProcess(){
    const draft=await api("api/process-draft");
    if(!draft){tell("这份草稿已处理。");return;}
    try{
      if(book?.id!==draft.source)await open(draft.source,draft.anchor);
      else await go(draft.anchor.page,draft.anchor.start);
    }catch(error){
      const copy=el("textarea",{readonly:true,"aria-label":"草稿内容"});
      copy.value=draft.body;
      dialog("暂时无法打开草稿原文",el("div",{class:"dialog-form"},
        el("p",{class:"muted"},error.message),
        el("blockquote",{},draft.anchor.quote),copy,
        el("details",{class:"history"},el("summary",{},"放弃这份草稿"),
          el("p",{},"放弃后不能恢复，请先复制需要保留的文字。"),
          button("确认放弃这份草稿",async()=>{await change("dismiss_draft",{draft});dialogClose();await onExit();},"quiet")),
        button("保留草稿并回到书库",async()=>{dialogClose();await onExit();},"primary")));
      return;
    }
    if(book?.id!==draft.source)return;
    await processEditor(draft.anchor,draft.mark_id?{id:draft.mark_id,note:draft.body}:null,true);
  }

  async function processEditor(anchor,mark,resuming=false) {
    const owner=book?.id, run=generation;
    const [current,questions]=await Promise.all([api("api/process-draft"),api("api/questions")]);
    if(!owner||run!==generation||book?.id!==owner||processSave)return;
    const markId=mark?.note&&!mark.external?mark.id:null;
    const recover=current?.source===owner && current.anchor?.page===anchor.page &&
      current.anchor.start===anchor.start && current.anchor.quote===anchor.quote &&
      JSON.stringify(current.anchor.rects||[])===JSON.stringify(anchor.rects||[]) &&
      (current.mark_id??null)===markId;
    if(current&&(!recover||(!resuming&&current.extra?.length))){
      dialog("还有一份过程笔记没写完",el("div",{class:"dialog-form"},
        el("blockquote",{},current.anchor.quote),el("p",{class:"draft-preview"},current.body),
        el("div",{class:"actions"},button("稍后再写",dialogClose,"quiet"),
          button("继续上次的草稿",async()=>{dialogClose();await resumeProcess();},"primary"))));
      return;
    }
    const linked=el("select",{"aria-label":"关联问题"},el("option",{value:""},"关联问题（可选）"),
      questions.map(q=>el("option",{value:q.id},q.title)));
    const editor=el("textarea",{placeholder:"写下这段话带给你的想法","aria-label":"过程笔记正文"});
    editor.value=recover?current.body:mark?.external?"":mark?.note||"";
    const reason=el("input",{placeholder:"修改原因","aria-label":"修改原因"});
    if(recover)reason.value=current.reason||"";
    const origin=recover?current:{source:owner,anchor,mark_id:markId};
    const make=()=>({...origin,body:editor.value,reason:reason.value});
    const saver=autosaver(make,draft=>change("process_draft",{draft}));
    processSave=saver;
    let busy=false;
    editor.oninput=reason.oninput=()=>{if(!busy)saver.touch();};
    const form=el("div",{class:"dialog-form"},el("blockquote",{},origin.anchor.quote),
      mark?.external?el("p",{class:"draft-preview"},"Zotero 批注 · "+mark.note):null,
      ...(origin.extra||[]).map(extra=>el("blockquote",{},extra.anchor.quote)),editor,markId?reason:null,linked);
    const panel=dialog(recover?"继续过程笔记":"过程笔记",form);
    async function finish(action){
      if(busy||processSave!==saver)return;
      busy=true;form.inert=true;
      try{
        await saver.flush();
        if(action==="commit")await change("process_commit",{draft:make(),question:Number(linked.value)||null});
        if(action==="discard")await change("dismiss_draft",{draft:make()});
        saver.close();processSave=null;panel.close();
        if(action!=="commit"||book?.id!==owner||generation!==run)return;
        hideSelection();
        if(book.format==="epub"){
          const index=page;
          const fresh=await api(`api/marks/${owner}/${index}`);
          if(page!==index||generation!==run)return;
          marks=fresh;setEpubText();layoutEpub(offset);
        } else for(const leaf of pdfLeaves){
          const fresh=await api(`api/marks/${owner}/${leaf.index}`);
          if(generation!==run||!pdfLeaves.includes(leaf))continue;
          leaf.marks=fresh;paintPdf(leaf);
        }
        renderMargin();
      }finally{form.inert=false;busy=false;}
    }
    const commit=button("保存",async()=>{
      if(!editor.value.trim())throw Error("请先写下过程笔记。");
      await finish("commit");
    },"primary");
    const discard=recover?el("details",{class:"history"},el("summary",{},"放弃草稿"),
      el("p",{class:"muted"},"只清除本次未保存的输入，已保存的笔记和高亮会保留。"),
      button("确认放弃这份草稿",()=>finish("discard"),"quiet")):null;
    form.append(el("div",{class:"actions"},discard,commit));
    const protect=event=>{
      if(processSave!==saver)return;
      event.preventDefault();
      void finish("close").catch(e=>tell(e.message,true));
    };
    panel.addEventListener("cancel",protect);
    panel.addEventListener("close",()=>panel.removeEventListener("cancel",protect),{once:true});
    if(mark?.id) {
      const references=el("details",{},el("summary",{},"这段原文出现在哪里"));
      references.ontoggle=safe(async()=>{
        if(!references.open||references.children.length>1)return;
        const links=await api("api/backlinks/"+mark.id);
        references.append(...(links.length?links.map(([label])=>el("p",{class:"muted"},label)):[el("p",{class:"muted"},"还没有引用这段原文。")]));
      });
      panel.querySelector(".dialog-form").append(references);
    }
    editor.focus();
  }

  function queueWires(){
    if(!stickyProcess||!book)return;
    cancelAnimationFrame(marginFrame);
    marginFrame=requestAnimationFrame(drawWires);
  }

  function drawWires(){
    if(!stage?.isConnected||!book)return;
    wires.replaceChildren();
    if(!stickyProcess || getComputedStyle(annotationRail).position==="absolute")return;
    const base=stage.getBoundingClientRect(), view=viewport.getBoundingClientRect();
    const rail=annotationRail.getBoundingClientRect();
    if(rail.left < view.right-1)return;
    const plans=[];
    let end=10;
    for(const note of annotationRail.querySelectorAll(".margin-note")){
      const anchor=note._mark.anchor;
      let rect;
      if(book.format==="epub"){
        const hit=gridNodes.find(n=>n.node && n.start<anchor.start+anchor.len && n.end>anchor.start && columnForOffset(n.end-1)>=spread);
        if(hit){
          const range=new Range();
          range.setStart(hit.node,Math.max(0,anchor.start-hit.start));
          range.setEnd(hit.node,Math.min(hit.node.length,anchor.start+anchor.len-hit.start));
          rect=[...range.getClientRects()].find(r=>r.width && r.right>view.left && r.left<view.right);
        }
      }else{
        rect=canvas.querySelector('[data-mark="'+note._mark.id+'"]')?.getBoundingClientRect();
      }
      const y=rect?(rect.top+rect.bottom)/2-base.top:end;
      const top=Math.max(end,Math.min(y-14,rail.height-note.offsetHeight-6));
      end=top+note.offsetHeight+7;
      plans.push({note,rect,top,y});
    }
    for(const {note,top} of plans){note.style.position="absolute";note.style.top=top+"px";}
    for(const {note,rect,y} of plans){
      if(!rect||y<0||y>base.height)continue;
      const finish=note.getBoundingClientRect().top-base.top+14;
      if(finish<0||finish>base.height)continue;
      const x=Math.min(rect.right-base.left+1,view.right-base.left-4), right=rail.left-base.left+7;
      const path=document.createElementNS(wires.namespaceURI,"path");
      path.setAttribute("d","M"+x+" "+y+" C"+(right-14)+" "+y+" "+(right-22)+" "+finish+" "+right+" "+finish);
      wires.append(path);
    }
  }

  function renderMargin(){
    if(!book)return;
    wires.replaceChildren();
    annotationRail.hidden=!stickyProcess;
    if(!stickyProcess){annotationRail.replaceChildren();return;}
    const available=book.format==="epub"
      ? marks.filter(({anchor})=>anchor && columnForOffset(anchor.start)<spread+columns && columnForOffset(anchor.start+anchor.len-1)>=spread)
      : pdfLeaves.filter(l=>!continuous || l.index===page).flatMap(l=>l.marks);
    const notes=available.filter(m=>m.note).sort((a,b)=>a.anchor.page-b.anchor.page||a.anchor.start-b.anchor.start);
    annotationRail.replaceChildren(...notes.map(m=>{
      const note=button(m.note,()=>{
        if(book.format==="epub")locateQuote(m.anchor,false);
        return processEditor(m.anchor,m);
      },"margin-note");
      note._mark=m;note.title=m.anchor.quote;
      return note;
    }));
    if(!notes.length)annotationRail.append(el("p",{class:"muted"},"当前页没有过程笔记"));
    if(!continuous)annotationRail.scrollTop=0;
    queueWires();
    for(const a of textLeaf?.getAnimations()||[])a.finished.then(queueWires,()=>{});
  }

  function toggleBoard(force){return boardAction(()=>showBoard(force));}
  async function showBoard(force){
    rememberSelection();
    const open=force??board.hidden;
    if(!open){boardGeneration++;await boardSave?.flush();boardSave?.close();boardSave=null;editor=null;board.hidden=true;return;}
    if(!board.hidden&&editor)return;
    board.hidden=false;
    await loadBoard(boardId);
  }

  async function loadBoard(id){
    const run=++boardGeneration;
    await boardSave?.flush();
    if(run!==boardGeneration||!book)return;
    try{
    const [notes,record]=await Promise.all([api(`api/notes/${book.id}`),api(`api/notes/${book.id}/${id??"default"}`)]);
    if(run!==boardGeneration||!book)return;
    const opened=unpackBoard(record.body);
    if(boardId!==id){
      await change("select_board",{book:book.id,id});
      if(run!==boardGeneration||!book)return;
    }
    boardSave?.close();
    boardId=id;
    const chooser=el("select",{"aria-label":"本书笔记"},notes.map(n=>el("option",{value:n.id??""},n.title||(n.id?"未命名笔记":"随读笔记"))));
    chooser.value=id??"";
    chooser.onchange=safe(()=>boardAction(()=>loadBoard(Number(chooser.value)||null)));
    editor=el("textarea",{placeholder:"在这里写下自己的思考","aria-label":"笔记板正文"});
    editor.value=opened.text;
    currentCitations=opened.citations;
    noteTitle=el("input",{placeholder:"标题（选填）","aria-label":"笔记标题"});
    noteTitle.value=record.title;
    boardSave=autosaver(boardPayload,data=>change("save_note",{...data,commit:false}));
    editor.oninput=noteTitle.oninput=()=>boardSave.touch();
    editor.ondragover=event=>{if(dragged)event.preventDefault();};
    editor.ondrop=safe(async event=>{
      const quote=dragged;
      if(!quote)return;
      event.preventDefault();dragged=null;await addCitation(quote);
    });
    const citations=el("div",{class:"citations",id:"citations"});
    board.replaceChildren(el("header",{class:"board-header"},el("strong",{},book.title),button("收起笔记板",()=>toggleBoard(false),"quiet")),
      el("div",{class:"board-tools"},chooser,button("+ 新笔记",()=>boardAction(async()=>{await boardSave.flush();await loadBoard(await change("new_note",{book:book.id}));}))),
      noteTitle,editor,citations,el("footer",{class:"actions"},
      button("保存",()=>boardAction(async()=>{await boardSave.flush();await change("save_note",{...boardPayload(),commit:true});tell("笔记已保存");}),"primary")));
    renderCitations();
    }catch(error){
      const chooser=board.querySelector("select");
      if(chooser)chooser.value=boardId??"";
      if(!editor)board.hidden=true;
      throw error;
    }
  }

  function boardPayload(){return {book:book.id,id:boardId,title:noteTitle.value,body:packBoard(editor.value,currentCitations)};}
  function renderCitations(){
    const slot=board.querySelector("#citations");
    slot.replaceChildren(...currentCitations.map((cite,i)=>{
      const entry=el("details",{},el("summary",{},`摘录 ${i+1} · ${cite.label}`));
      if(!cite.target)entry.append(button("选择显示文字",async()=>{
        const found=await api("api/quote/"+cite.id);
        const original=found.anchor.quote;
        const field=el("textarea",{"aria-label":"摘录原文",readonly:true});
        field.value=original;
        function setLabel(label){
          if(!label.trim())throw Error("请在原文中选中要显示的文字。");
          cite.label=label;boardSave.touch();renderCitations();dialogClose();
        }
        dialog("选择显示文字",el("div",{class:"dialog-form"},field,el("div",{class:"actions"},
          button("显示全文",()=>setLabel(original)),button("使用选中文字",()=>setLabel(original.slice(field.selectionStart,field.selectionEnd)),"primary"))));
      },"quiet"),button("回到原文",async()=>{
        const found=await api(`api/quote/${cite.id}`);
        if(found.book!==book.id)await open(found.book,found.anchor);
        else{await go(found.anchor.page,found.anchor.start);if(book.format==="epub")locateQuote(found.anchor);}
      },"quiet"));
      return entry;
    }));
  }

  async function addCitation(anchor){
    await boardAction(async()=>{
    await showBoard(true);
    await boardSave.flush();
    const next=currentCitations.length;
    const from=editor.selectionStart,to=editor.selectionEnd;
    const replacement=editor.value.slice(0,from)+token(next)+editor.value.slice(to);
    const citations=[...currentCitations,{id:0,label:anchor.quote}];
    const result=await change("cite",{...boardPayload(),anchor,body:packBoard(replacement,citations)});
    const converted=unpackBoard(result.body);
    editor.value=converted.text;currentCitations=converted.citations;
    hideSelection();renderCitations();
    editor.setSelectionRange(from+token(next).length,from+token(next).length);
    });
    editor?.focus({preventScroll:true});
  }

  function comparePicker(catalog){
    const activeBook=book.id;
    const options=el("div",{class:"checklist"});
    for(const candidate of catalog.books){
      if(candidate.id===activeBook)continue;
      options.append(button(candidate.title,async()=>{
        await companion?.close();
        frame.querySelector(".companion")?.remove();
        rememberSelection();
        shelf.hidden=true;
        const holder=el("div",{class:"companion"});
        frame.insertBefore(holder,board);
        companion=createReader({api,change,element:el,tell,dialog,autosaver,mount:holder,secondary:true,
          onExit:async()=>{await companion.close();companion=null;holder.remove();}});
        companion.setColors(activeColor,palette);
        companion.allowOcr(nativeOcr);
        dialogClose();
        await companion.open(candidate.id);
      }));
    }
    if(!options.children.length)options.append(el("p",{class:"muted"},"请先导入第二本书。"));
    dialog("选择对照书",options);
  }

  function back(){
    if(!book)return false;
    const action=board&&!board.hidden?()=>toggleBoard(false):onExit;
    void safe(action)();
    return true;
  }
  return { open, close, flush, setColors, allowOcr, back, resumeProcess };
}
