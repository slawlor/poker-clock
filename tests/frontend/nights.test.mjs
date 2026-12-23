import { test } from "node:test";
import assert from "node:assert/strict";
import { script } from "./assets.mjs";
import vm from "node:vm";

function tools() {
  const element = () => ({
    value:"", children:[], append(){}, replaceChildren(){}, querySelector:()=>({})
  });
  const fields = {};
  const context = {
    fields, document:{getElementById:id=>fields[id]??=element(), createElement:element},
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

test("advancing hands keeps the reviewed revision and does not fetch private guest lists", async () => {
  const context = tools();
  const paths = [];
  context.post = async (path, request) => {
    paths.push(path);
    assert.equal(request.revision, 2);
    return {id:1, revision:3};
  };
  context.api = async path => {
    paths.push(path);
    return {rotation:{current:"PLO", next:"PLO5"}};
  };
  context.showError = (_,e)=>{throw e};
  vm.runInContext("selected={id:1,revision:2,night:{published:true,hands:1,mode:'hands'}}",context);
  await vm.runInContext("save({...selected.night,hands:2},[],true)",context);
  assert.equal(vm.runInContext("selected.revision",context),3);
  assert.equal(vm.runInContext("selected.night.hands",context),2);
  assert.deepEqual(paths,["/api/nights","/api/nights/1/rotation"]);
});

test("a recap omits the next private night unless the host chooses it", async () => {
  const context = tools();
  vm.runInContext(`
    selected = {night:{label:"Friday",starts_at:1}};
    nights = [{night:{label:"Private group",starts_at:Date.now()/1000+600}}];
    message = lines => globalThis.preview=lines.join(" ");
  `,context);
  context.fields["include-next"]={checked:false};
  context.fields["recap-options"]={querySelectorAll:()=>[]};
  await context.recap();
  assert.doesNotMatch(context.preview,/Private group/);
  context.fields["include-next"].checked=true;
  await context.recap();
  assert.match(context.preview,/Private group/);
});

test("recap promotion line matches the reserve-adjusted board amount", () => {
  const {promoAvailable} = tools();
  assert.equal(promoAvailable({available:10000,rules:{reserve_cents:2500}}), 7500);
  assert.equal(promoAvailable({available:1000,rules:{reserve_cents:2500}}), 0);
  assert.equal(promoAvailable({available:1000,rules:{reserve_cents:0}}), 1000);
});

test("copying a level-rotation night produces a saveable manual copy with a warning", () => {
  const context = tools();
  context.fields["night-form"] = {reset(){}};
  context.fields["recap-options"] = {querySelectorAll:()=>[]};
  const night = mode => `selected={id:1,revision:1,night:{label:"Friday",starts_at:1800000000,` +
    `invitation:"",guests:[],tournament_id:5,published:true,games:["PLO"],mode:"${mode}",` +
    `interval:2,offset:3,hands:0}}; dirty=false; newNight(true);`;
  // Level rotation needs a linked tournament, which the copy
  // drops, so the copy must not keep the level mode (the server
  // would reject the save) and must say what changed.
  vm.runInContext(night("level"), context);
  assert.equal(context.fields["rotation-mode"].value, "manual");
  assert.equal(context.fields["link-event"].value, "");
  assert.match(context.fields["night-error"].textContent, /level rotation/i);
  assert.match(context.fields["night-error"].textContent, /manual/i);
  // Other modes copy as-is, with no warning.
  vm.runInContext(night("hands"), context);
  assert.equal(context.fields["rotation-mode"].value, "hands");
  assert.equal(context.fields["night-error"].textContent, "");
});
