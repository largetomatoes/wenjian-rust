import test from "node:test";
import assert from "node:assert/strict";
import { activeSection, tocRows, pageIndex } from "../windows/ui/navigation.js";
globalThis.matchMedia=()=>({matches:false});
const {packBoard, unpackBoard}=await import("../windows/ui/reading.js");
const entries=[
  {title:'第一卷',depth:0,page:0},
  {title:'历史',depth:1,page:0,fragment:'a'},
  {title:'第二节 阅读与经验',depth:2,page:0,fragment:'b'},
  {title:'第二卷',depth:0,page:2},
];
test("same resource sections and unknown ids",()=>{
  assert.equal(activeSection(entries,0,{a:12,b:98},11),0);
  assert.equal(activeSection(entries,0,{a:12,b:98},12),1);
  assert.equal(activeSection(entries,0,{a:12,b:98},98),2);
  assert.equal(activeSection(entries,0,{},120),0);
  assert.equal(activeSection(entries,2,{},0),3);
});
test("nested folds survive a search",()=>{
  const folds=new Set([0,1]);
  assert.deepEqual(tocRows(entries,folds,""),[0,3]);
  assert.deepEqual(tocRows(entries,folds,"经验  阅读"),[2]);
  folds.delete(0);
  assert.deepEqual(tocRows(entries,folds,""),[0,1,3]);
});
test("large contents, last chapter searchable",()=>{
  const long=Array.from({length:5000},(_,i)=>({depth:i===0?0:1,title:"Chapter "+i}));
  assert.deepEqual(tocRows(long,new Set([0]),"chapter 4999"),[4999]);
});
const estimated=[{chapter:0,offset:0},{chapter:1,offset:10},{chapter:1,offset:130}];
test("estimated page and invalid input",()=>{
  const map=pageIndex({estimated,printed:[]});
  assert.equal(map.at(1,129),"2");
  assert.equal(map.at(1,130),"3");
  assert.deepEqual(map.target("３"),estimated[2]);
  for(const input of ['0','4','3a','-1','1.5',''])assert.throws(()=>map.target(input));
  assert.equal(pageIndex({estimated:[],printed:[]}),null);
});
test("printed labels and duplicate page numbers",()=>{
  const map=pageIndex({estimated,printed:estimated.map((target,i)=>({target,label:i===1?"ix":"1"}))});
  assert.deepEqual(map.target("IX",0,0),estimated[1]);
  assert.deepEqual(map.target("1",1,0),estimated[2]);
  assert.throws(()=>map.target("1",2,0));
});
test("long CJK excerpt, newlines, emoji, full and abbreviated labels",()=>{
  const text="我想到【摘录1】。\n再看【摘录2】";
  const citations=[{id:11,label:"思考与原文".repeat(30)+"🖋"},{id:12,label:"短摘录"}];
  assert.deepEqual(unpackBoard(packBoard(text,citations)),{text,citations});
  assert.equal(packBoard("只剩正文",citations),"只剩正文");
});
