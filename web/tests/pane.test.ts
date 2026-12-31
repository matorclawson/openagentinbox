import {test} from "node:test";
import assert from "node:assert/strict";
import {currentAddress, sentContext} from "../app/pane.ts";
const active = new Set(["operator","peer"]);
test("forged, stale and duplicate Sent hints cannot select a different sender",()=>{
  for(const hints of [["missing"],["peer"],["peer","operator"],["operator"]]){
    assert.deepEqual(sentContext(hints,undefined,active,"operator"),{box:"operator",sent:true});
    assert.equal(sentContext(hints,undefined,active,undefined),undefined);
    assert.equal(sentContext(hints,undefined,active,null),undefined);
  }
  assert.equal(sentContext([],{box:"peer",sent:true},active,null),undefined);
});
test("thread context follows historical visibility even outside the live roster",()=>{
  const pane=(hint:string,allowed:boolean)=>sentContext([hint],undefined,new Set(),undefined,"peer",allowed);
  assert.equal(pane("operator",true),undefined);
  assert.equal(pane("peer",false),undefined);
  assert.deepEqual(pane("peer",true),{box:"peer",sent:true});
});
test("rename preserves the current seat and validated navigation keeps older rows",()=>{
  const sender = currentAddress("old-peer",[["peer",1,"old-peer"]]);
  const pane = sentContext(["old-peer"],undefined,active,sender);
  assert.deepEqual(pane,{box:"peer",sent:true});
  assert.deepEqual(sentContext(["peer"],pane,active,undefined),pane);
  assert.equal(sentContext(["operator"],pane,active,undefined),undefined);
});
test("server-confirmed archived senders survive roster loss but not denial",()=>{
  const old = {box:"retired",sent:true};
  const empty = new Set<string>();
  assert.deepEqual(sentContext(["old-address"],undefined,empty,"retired"),old);
  assert.equal(sentContext(["retired"],old,empty,null),undefined);
  assert.equal(sentContext(["retired"],old,active,undefined,"retired",false),undefined);
  assert.equal(sentContext(["retired"],undefined,empty,undefined),undefined);
});
test("archived sibling stays visible in flight only after same-account confirmation",()=>{
  const previous={box:"retired",sent:true}, known=new Set<string>();
  const resolve=(confirmation?:string,answer?:string|null)=>
    sentContext(["retired"],previous,known,answer,undefined,undefined,confirmation);
  assert.equal(resolve(),undefined);
  assert.equal(resolve("different"),undefined);
  assert.deepEqual(resolve("retired"),previous);
  assert.equal(resolve("retired",null),undefined);
  assert.deepEqual(resolve("retired","renamed"),{box:"renamed",sent:true});
  assert.equal(sentContext(["retired"],previous,known,undefined,"retired",false,"retired"),undefined);
});
