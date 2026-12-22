// Chapter and offset always refer to the publication, never to the current window.
export function activeSection(entries,page,fragments,offset){
  let best=-1, bestPage=-1, bestAt=-1;
  for(let i=0;i<entries.length;i++){
    const item=entries[i];
    if(item.page>page || item.page<bestPage)continue;
    const at=item.page===page && item.fragment ? fragments?.[item.fragment] : 0;
    if(!Number.isInteger(at)||at>offset)continue;
    if(item.page>bestPage||at>=bestAt){best=i;bestPage=item.page;bestAt=at;}
  }
  return best;
}

export function tocRows(entries,folds,search){
  const keys=search.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  let hidden=null;
  const rows=[];
  entries.forEach((item,index)=>{
    if(keys.length){
      const title=item.title.toLocaleLowerCase();
      if(keys.every(k=>title.includes(k)))rows.push(index);
    }else{
      if(hidden!==null && item.depth>hidden)return;
      hidden=folds.has(index)?item.depth:null;
      rows.push(index);
    }
  });
  return rows;
}

export function openContents({entries,index,folds,choose,dialog,el,button}){
  const field=el("input",{type:"search",placeholder:"查找章节","aria-label":"查找章节"});
  const sheet=el("div",{class:"toc-sheet"});
  const scroll=el("div",{class:"toc-scroll",tabindex:"0"},sheet);
  let rows=[], last=-1;
  const height=44;
  const panel=dialog("目录",el("div",{class:"toc-drawer"},field,scroll));
  function render(){
    const start=Math.max(0,Math.floor(scroll.scrollTop/height)-5);
    if(last===start)return;
    last=start;
    const batch=document.createDocumentFragment();
    for(let j=start;j<Math.min(rows.length,start+Math.ceil(scroll.clientHeight/height)+12);j++){
      const i=rows[j],item=entries[i];
      const expand=!field.value.trim() && entries[i+1]?.depth>item.depth;
      const fold=expand?button(folds.has(i)?"›":"⌄",()=>{
        if(folds.has(i))folds.delete(i);else folds.add(i);
        filter(false);
      },"quiet"):el("span");
      if(expand){fold.setAttribute("aria-expanded",String(!folds.has(i)));fold.title=folds.has(i)?"展开小节":"收起小节";}
      const open=button(item.title,async()=>{panel.close();await choose(item);},"quiet");
      open.title=item.title;
      const row=el("div",{class:"toc-row","aria-current":String(i===index)},fold,open);
      row.style.top=j*height+"px";row.style.paddingLeft=Math.min(5,item.depth||0)*13+"px";
      batch.append(row);
    }
    sheet.replaceChildren(...(rows.length?[batch]:[el("p",{class:"muted"},"没有匹配的章节")]));
  }
  function filter(reset){
    rows=tocRows(entries,folds,field.value);
    sheet.style.height=Math.max(1,rows.length)*height+"px";
    if(reset)scroll.scrollTop=0;
    last=-1;render();
  }
  let depth=entries[index]?.depth??0;
  for(let i=index-1;i>=0 && depth>0;i--){
    if(entries[i].depth<depth){folds.delete(i);depth=entries[i].depth;}
  }
  field.oninput=()=>filter(true);
  scroll.onscroll=render;
  filter(true);
  scroll.scrollTop=Math.max(0,rows.indexOf(index)*height-scroll.clientHeight/3);
  render();
  const observer=new ResizeObserver(()=>{last=-1;render();});
  observer.observe(scroll);
  panel.addEventListener("close",()=>observer.disconnect(),{once:true});
  field.onkeydown=e=>{if(e.key==="Enter"&&!e.isComposing&&rows.length===1){panel.close();void choose(entries[rows[0]]);}};
}

export function pageIndex(map){
  const printed=map.printed.length>0;
  const list=printed?map.printed:map.estimated;
  if(!list.length)return null;
  const loc=i=>printed?list[i].target:list[i];
  const label=i=>i<0?"":printed?list[i].label:String(i+1);
  const clean=s=>s.trim().normalize("NFKC").toLowerCase();
  return {
    printed,total:printed?label(list.length-1):String(list.length),
    at(page,offset){
      let low=0,high=list.length;
      while(low<high){
        const mid=(low+high)>>>1,x=loc(mid);
        if(x.chapter<page||x.chapter===page&&x.offset<=offset)low=mid+1;else high=mid;
      }
      return label(printed?low-1:Math.max(0,low-1));
    },
    target(value,page,offset){
      const key=clean(value);
      if(!printed){
        if(!/^\d+$/.test(key)||!list[Number(key)-1])throw Error("请输入 1 到 "+list.length+" 之间的估算页码。");
        return list[Number(key)-1];
      }
      const hits=list.filter(item=>clean(item.label)===key).map(x=>x.target);
      if(!hits.length)throw Error("原书没有这个页码。");
      if(hits.length===1)return hits[0];
      const local=hits.filter(x=>x.chapter===page).sort((a,b)=>Math.abs(a.offset-offset)-Math.abs(b.offset-offset));
      if(!local.length)throw Error("书中有多个相同页码，请先用目录打开对应章节。");
      return local[0];
    }
  };
}
