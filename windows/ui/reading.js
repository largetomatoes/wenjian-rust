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
  let gridNodes=[], pdfLeaves=[], textLayerTasks=[], pdfTask, resize, pdfZoom=1, lastResize="", layerNumber=0;
  let boardId=null, currentCitations=[], editor, noteTitle, stickyProcess=false, processSave;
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

  async function flush() {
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
    generation++;
    clearTimeout(selectionTimer);
    selectionEvents?.abort();
    resize?.disconnect();
    boardSave?.close(); positionSave?.close(); processSave?.close();
    boardSave=positionSave=processSave=null;
    for (const task of textLayerTasks) task.cancel?.();
    textLayerTasks=[];
    for (const layer of pdfLeaves) layer.renderTask?.cancel();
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
      } else {
        const number=Number(value)-1;
        if(!Number.isInteger(number)||number<0||number>=total)throw Error("请输入本章范围内的页码。");
        await revealSpread(Math.floor(number/columns)*columns,true);
      }
      pageInput.blur();
    });
    const totalLabel=el("span",{class:"page-total",id:"page-total"});
    chapterMenu=el("select",{"aria-label":"目录",id:"chapter-list"});
    chapterMenu.onchange=safe(async()=>{
      const toc=book.toc[Number(chapterMenu.value)];
      if(toc) await go(toc.page,0,toc.fragment);
    });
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
    stage=el("div",{class:"reader-stage"},viewport,annotationRail,markTools);
    const arrows=el("div",{class:"page-arrows"},
      button("‹",()=>turn(-1),"page-edge prev"),
      button("›",()=>turn(1),"page-edge next"));
    arrows.children[0].setAttribute("aria-label","页边上一页");
    arrows.children[1].setAttribute("aria-label","页边下一页");
    stage.append(arrows);
    const bar=el("div",{class:"reader-nav"},previous,pageInput,totalLabel,next,chapterMenu,
      book.format==="pdf"?addChapter:null,book.format==="pdf"?zoom:null);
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
    if(anchor && book?.format==="epub")locateQuote(anchor);
    const owner=book?.id;
    resize=new ResizeObserver(()=>{if(book?.id===owner)void rerender(false).catch(error=>tell(error.message,true));});
    resize.observe(viewport);
    viewport.focus({preventScroll:true});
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
    const entries=(book.toc||[]).map((item,index)=>el("option",{value:index},`${"　".repeat(item.depth||0)}${item.title}`));
    chapterMenu.replaceChildren(el("option",{value:""},"目录"),...entries);
    chapterMenu.disabled=!entries.length;
    let match=-1;
    for(const [index,entry] of (book.toc||[]).entries())if(entry.page<=page)match=index;
    chapterMenu.value=match<0?"":String(match);
  }

  async function go(index, anchor=0, fragment, last=false) {
    if(!book)return;
    const owner=book.id;
    const run=++layerNumber;
    hideSelection();
    if(book.format==="epub") {
      const requested=Math.max(0,Math.min(book.entries-1,index));
      const id=book.id;
      if(!chapter||page!==requested) {
        const [chapterData,allMarks]=await Promise.all([api(chapterPath(id,requested)),api(`api/marks/${id}/${requested}`)]);
        if(run!==layerNumber||book?.id!==id)return;
        chapter=chapterData; marks=allMarks; page=requested;
        setEpubText();
      }
      offset=last?chapter.text.length:Math.min(chapter.text.length,chapter.fragments[fragment]??anchor);
      layoutEpub(offset);
    } else {
      page=Math.max(0,Math.min(pdf.numPages-1,index));
      offset=0;
      await layoutPdf();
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
        if(image)piece.append(el("img",{src:`image/${book.id}/${page}/${image.id}`,alt:image.label,draggable:"false"}));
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
    const threshold=document.body.classList.contains("mobile-app")?850:965;
    return width >= threshold ? 2 : 1;
  }

  function layoutEpub(at, animate=false) {
    viewport.classList.remove("pdf-mode");
    canvas.className="reader-sheet epub-sheet";
    const width=Math.max(260,viewport.clientWidth-62);
    const height=Math.max(175,viewport.clientHeight-20);
    const imageOnly=chapter.images.length===1&&chapter.text.replace(/〔图片[^〕]*〕/g,"").trim()==="";
    columns=imageOnly?1:computeColumns();
    const sheetWidth=Math.min(width,columns===2?1160:680);
    const leafWidth=Math.floor(sheetWidth/columns);
    const margin=Math.max(25,Math.round(leafWidth*.10));
    const textWidth=Math.max(80,leafWidth-margin*2);
    const gap=margin*2;
    pitch=textWidth+gap;
    canvas.style.width=`${leafWidth*columns}px`;
    canvas.style.height=`${height}px`;
    canvas.style.setProperty("--paper-margin",`${margin}px`);
    canvas.classList.toggle("spread",columns===2);
    textLeaf.style.setProperty("--leaf-width",`${textWidth}px`);
    textLeaf.style.setProperty("--leaf-gap",`${gap}px`);
    textLeaf.style.setProperty("--leaf-height",`${Math.max(110,height-70)}px`);
    screenSize=textWidth*columns+gap*(columns-1);
    textLeaf.parentNode.style.setProperty("--text-width",`${screenSize}px`);
    total=Math.max(1,Math.round((textLeaf.scrollWidth+gap)/pitch));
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

  async function turn(step) {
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
    const visible=book.format==="epub"?Math.min(total,spread+columns):Math.min(pdf.numPages,page+columns);
    const first=book.format==="epub"?spread+1:pdfLeaves[0]?.index+1||page+1;
    const count=book.format==="epub"?total:pdf.numPages;
    if(document.activeElement!==pageInput)pageInput.value=String(first);
    frame.querySelector("#page-total").textContent=`/ ${count}`;
    if(book.format==="epub"){
      const printed=chapter.pageBreaks.filter(([,at])=>at<=offset).at(-1)?.[0];
      const percentage=Math.floor(((page+(total>1?spread/total:0))/book.entries)*100);
      const section=(book.toc||[]).filter(x=>x.page<=page).at(-1)?.title;
      folio.textContent=printed?`原书第 ${printed} 页`:`${section||"EPUB"} · ${first===visible?first:`${first}–${visible}`} / ${count} · 约 ${percentage}%`;
    } else folio.textContent=`${first===visible?first:`${first}–${visible}`} / ${count}`;
  }

  async function rerender(force){
    if(!book||frame?.isConnected===false)return;
    const size=`${viewport.clientWidth}:${viewport.clientHeight}`;
    if(!force&&lastResize===size)return;
    const id=book.id;
    rendering=rendering.catch(()=>{}).then(async()=>{
      if(book?.id!==id)return;
      if(book.format==="epub"&&chapter){
        rememberSelection();layoutEpub(offset);updateFolio();renderMargin();
      } else if(pdf) {
        await layoutPdf();updateFolio();renderMargin();
      }
    });
    await rendering;
  }

  async function layoutPdf(){
    const layer=++layerNumber;
    for(const l of pdfLeaves)l.renderTask?.cancel();
    for(const task of textLayerTasks)task.cancel?.();
    textLayerTasks=[];
    pdfLeaves=[];
    viewport.classList.add("pdf-mode");
    canvas.className="reader-sheet pdf-sheets";
    canvas.removeAttribute("style");
    columns=computeColumns();
    const start=columns===2?page-page%2:page;
    const maxPage=Math.min(pdf.numPages,start+columns);
    const width=Math.max(160,(viewport.clientWidth-72-(maxPage-start-1)*14)/Math.max(1,maxPage-start));
    canvas.replaceChildren();
    lastResize=`${viewport.clientWidth}:${viewport.clientHeight}`;
    for(let index=start;index<maxPage;index++){
      const source=await pdf.getPage(index+1);
      if(layer!==layerNumber||!book)return;
      const natural=source.getViewport({scale:1});
      const view=source.getViewport({scale:Math.min(width/natural.width,1.65)*pdfZoom});
      const ratio=Math.max(1,Math.min(devicePixelRatio,2,Math.sqrt(7_000_000/(view.width*view.height))));
      const paper=el("section",{class:"pdf-page",data:{page:index}, "aria-label":`PDF 第 ${index+1} 页`});
      paper.style.width=`${view.width}px`;paper.style.height=`${view.height}px`;
      paper.style.setProperty("--scale-factor",view.scale);
      paper.style.setProperty("--total-scale-factor",view.scale);
      const bitmap=el("canvas",{width:Math.ceil(view.width*ratio),height:Math.ceil(view.height*ratio)});
      const text=el("div",{class:"textLayer"});
      const highlights=el("div",{class:"pdf-highlights"});
      paper.append(bitmap,highlights,text);
      canvas.append(paper);
      const renderTask=source.render({canvas:bitmap,canvasContext:bitmap.getContext("2d"),viewport:view,transform:ratio===1?null:[ratio,0,0,ratio,0,0]});
      const textTask=new book.pdfjs.TextLayer({textContentSource:source.streamTextContent(),container:text,viewport:view});
      const leaf={index,view,paper,text,highlights,renderTask,marks:[]};
      pdfLeaves.push(leaf);
      textLayerTasks.push(textTask);
      const sourceId=book.id;
      void renderTask.promise.catch(error=>{if(error.name!=="RenderingCancelledException"&&layer===layerNumber)tell(error.message,true);});
      void textTask.render().then(()=>{
        if(nativeOcr && !text.textContent.trim()){
          ocrQueue=ocrQueue.catch(()=>{}).then(()=>recognizePage(leaf,bitmap,layer,sourceId));
          void ocrQueue.catch(error=>{
            if(layer===layerNumber && book?.id===sourceId && error.name!=="RenderingCancelledException")tell(error.message,true);
          });
        }
      }).catch(error=>{if(error.name!=="AbortException"&&layer===layerNumber)tell(error.message,true);});
      leaf.marks=await api(`api/marks/${sourceId}/${index}`);
      if(layer!==layerNumber||book?.id!==sourceId)return;
      paintPdf(leaf);
    }
  }


  async function recognizePage(leaf, bitmap, layer, sourceId) {
    if(layer!==layerNumber || book?.id!==sourceId)return;
    let lines=recognizedPages.get(leaf.index);
    if(!lines){
      await leaf.renderTask.promise;
      if(layer!==layerNumber || book?.id!==sourceId)return;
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
      if(book?.id!==sourceId)return;
      if(recognizedPages.size>=8)recognizedPages.delete(recognizedPages.keys().next().value);
      recognizedPages.set(leaf.index,lines);
    }
    if(layer!==layerNumber || book?.id!==sourceId || !lines.length || viewport.contains(getSelection().anchorNode))return;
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
      markTools.hidden=true;return;
    }
    selected=anchor;
    if(book.format==="epub")offset=anchor.start;
    const point=selection.getRangeAt(0).getBoundingClientRect();
    showMarkTools(point);
  }

  function existingMark(event){
    if(book.format==="epub"){
      const token=event.target.closest?.("[data-mark]");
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
    if(scroll){offset=anchor.start;layoutEpub(offset);}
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
    markTools.replaceChildren(...(mark?.note?[]:[ordinary]),button(mark?.note?"编辑过程笔记":"过程笔记",()=>processEditor(anchor,mark)),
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

  async function processEditor(anchor,mark) {
    const current=await api("api/process-draft");
    const questions=await api("api/questions");
    const linked=el("select",{"aria-label":"关联问题"},el("option",{value:""},"关联问题（可选）"),
      questions.map(q=>el("option",{value:q.id},q.title)));
    const recover=current?.source===book.id&&current?.anchor?.page===anchor.page&&current?.anchor?.start===anchor.start;
    const editor=el("textarea",{placeholder:"写下这段话带给你的想法","aria-label":"过程笔记正文"});
    editor.value=recover?current.body:mark?.note||"";
    const reason=el("input",{placeholder:"修改原因","aria-label":"修改原因"});
    const make=()=>({source:book.id,anchor,mark_id:mark?.note?mark.id:null,body:editor.value,reason:reason.value});
    processSave=autosaver(make,draft=>change("process_draft",{draft}));
    editor.oninput=reason.oninput=()=>processSave.touch();
    const panel=dialog("过程笔记",el("div",{class:"dialog-form"},el("blockquote",{},anchor.quote),editor,mark?.note?reason:null,linked,
      button("保存",async()=>{
        if(!editor.value.trim())throw Error("请先写下过程笔记。");
        await processSave.flush();
        await change("process_commit",{draft:make(),question:Number(linked.value)||null});
        processSave.close();processSave=null;dialogClose();hideSelection();
        if(book.format==="epub"){
          marks=await api(`api/marks/${book.id}/${page}`);
          setEpubText();layoutEpub(offset);
        } else for(const leaf of pdfLeaves){leaf.marks=await api(`api/marks/${book.id}/${leaf.index}`);paintPdf(leaf);}
        renderMargin();
      },"primary")));
    const protect=event=>{
      if(!processSave)return;
      event.preventDefault();
      void processSave.flush().then(()=>{processSave.close();processSave=null;panel.close();}).catch(()=>{});
    };
    panel.addEventListener("cancel",protect);
    panel.addEventListener("close",()=>panel.removeEventListener("cancel",protect),{once:true});
    editor.focus();
  }

  function renderMargin(){
    const available=book.format==="epub"
      ? marks.filter(({anchor})=>columnForOffset(anchor.start)<spread+columns && columnForOffset(anchor.start+anchor.len-1)>=spread)
      : pdfLeaves.flatMap(l=>l.marks);
    annotationRail.replaceChildren(...available.filter(m=>m.note).map(m=>
      button(m.note,()=>{
        if(book.format==="epub")locateQuote(m.anchor);
        const element=stage.querySelector(`[data-mark="${m.id}"]`);
        element?.scrollIntoView({block:"nearest",inline:"nearest"});
        return processEditor(m.anchor,m);
      },"margin-note")));
    annotationRail.hidden=!stickyProcess;
    if(stickyProcess&&!annotationRail.children.length)
      annotationRail.append(el("p",{class:"muted"},"当前页没有过程笔记"));
  }

  async function toggleBoard(force){
    rememberSelection();
    const open=force??board.hidden;
    if(!open){await boardSave?.flush();boardSave?.close();boardSave=null;board.hidden=true;return;}
    if(!board.hidden&&editor)return;
    board.hidden=false;
    await loadBoard(boardId);
  }

  async function loadBoard(id){
    await boardSave?.flush();boardSave?.close();
    const [notes,record]=await Promise.all([api(`api/notes/${book.id}`),api(`api/notes/${book.id}/${id??"default"}`)]);
    boardId=id;
    const opened=unpackBoard(record.body);
    const chooser=el("select",{"aria-label":"本书笔记"},notes.map(n=>el("option",{value:n.id??""},n.title||(n.id?"未命名笔记":"随读笔记"))));
    chooser.value=id??"";
    chooser.onchange=safe(()=>loadBoard(Number(chooser.value)||null));
    editor=el("textarea",{placeholder:"在这里写下自己的思考","aria-label":"笔记板正文"});
    editor.value=opened.text;
    currentCitations=opened.citations;
    noteTitle=el("input",{placeholder:"标题（选填）","aria-label":"笔记标题"});
    noteTitle.value=record.title;
    boardSave=autosaver(boardPayload,data=>change("save_note",{...data,commit:false}));
    editor.oninput=noteTitle.oninput=()=>boardSave.touch();
    editor.ondragover=event=>{if(dragged||selected)event.preventDefault();};
    editor.ondrop=safe(async event=>{
      const quote=dragged||selected;
      if(!quote)return;
      event.preventDefault();dragged=null;await addCitation(quote);
    });
    const citations=el("div",{class:"citations",id:"citations"});
    board.replaceChildren(el("header",{class:"board-header"},el("strong",{},book.title),button("收起笔记板",()=>toggleBoard(false),"quiet")),
      el("div",{class:"board-tools"},chooser,button("+ 新笔记",async()=>{await boardSave.flush();await loadBoard(await change("new_note",{book:book.id}));})),
      noteTitle,editor,citations,el("footer",{class:"actions"},
      button("保存",async()=>{await boardSave.flush();await change("save_note",{...boardPayload(),commit:true});tell("笔记已保存");},"primary")));
    renderCitations();
  }

  function boardPayload(){return {book:book.id,id:boardId,title:noteTitle.value,body:packBoard(editor.value,currentCitations)};}
  function renderCitations(){
    const slot=board.querySelector("#citations");
    slot.replaceChildren(...currentCitations.map((cite,i)=>{
      const entry=el("details",{},el("summary",{},`摘录 ${i+1} · ${cite.label.slice(0,30)}`),el("blockquote",{},cite.label));
      if(!cite.target)entry.append(button("回到原文",async()=>{
        const found=await api(`api/quote/${cite.id}`);
        if(found.book!==book.id)await open(found.book,found.anchor);
        else{await go(found.anchor.page,found.anchor.start);if(book.format==="epub")locateQuote(found.anchor);}
      },"quiet"));
      return entry;
    }));
  }

  async function addCitation(anchor){
    await toggleBoard(true);
    await boardSave.flush();
    const next=currentCitations.length;
    const from=editor.selectionStart,to=editor.selectionEnd;
    const replacement=editor.value.slice(0,from)+token(next)+editor.value.slice(to);
    const citations=[...currentCitations,{id:0,label:anchor.quote}];
    const result=await change("cite",{...boardPayload(),anchor,body:packBoard(replacement,citations)});
    const converted=unpackBoard(result.body);
    editor.value=converted.text;currentCitations=converted.citations;
    hideSelection();renderCitations();editor.focus();
    editor.setSelectionRange(from+token(next).length,from+token(next).length);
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
  return { open, close, flush, setColors, allowOcr, back };
}
