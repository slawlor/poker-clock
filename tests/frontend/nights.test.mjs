import { test } from "node:test";
import assert from "node:assert/strict";
import { script } from "./assets.mjs";
import vm from "node:vm";

function tools() {
  const element = () => ({
    value:"", children:[], append(){}, replaceChildren(){}, querySelector:()=>({})
  });
  const context = {
    document:{getElementById:element, createElement:element},
    navigator:{}, nav:()=>"", loadFeatures:()=>new Promise(()=>{})
  };
  vm.runInNewContext(script("pages/admin_nights"),context);
  return context;
}

test("pot-limit separates the raise-to amount from chips behind", () => {
  const {potLimit} = tools();
  const maximum = potLimit(150, 50, 20, null);
  assert.equal(maximum.total, 270);
  assert.equal(maximum.additional, 250);
  assert.equal(potLimit(150, 50, 20, 35).total, 55);
  assert.equal(potLimit(100, 0, 0, null).total, 100);
  assert.throws(()=>potLimit(10, 50, 0, null), /Include/);
});

test("dead money, all-ins and unmatched chips reconcile to every cent", () => {
  const {splitPots} = tools();
  const seats = [100,75,50,25].map((bet,i)=>({bet, folded:i===3}));
  assert.deepEqual(JSON.parse(JSON.stringify(splitPots(seats))), [
    {cents:175, eligible:[0,1,2], refund:false},
    {cents:50, eligible:[0,1], refund:false},
    {cents:25, eligible:[0], refund:true}
  ]);
  assert.throws(()=>splitPots(seats.map(s=>({...s, folded:true}))),/folds/);
  assert.equal(splitPots([{bet:501},{bet:501},{bet:501}])[0].cents,1503);
});
