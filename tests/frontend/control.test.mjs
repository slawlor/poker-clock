import {test} from "node:test";
import assert from "node:assert/strict";
import vm from "node:vm";
import {script} from "./assets.mjs";

function controlRoom() {
  let socket;
  const fields = {};
  const el = id => fields[id] ??= {addEventListener(){}, replaceChildren(){}};
  const context = {
    document:{getElementById:el, addEventListener(){}, hidden:true},
    location:{protocol:"http:",host:"localhost"}, window:{addEventListener(){}},
    nav:() => "", pathId:() => 1, setInterval(){}, loadFeatures:() => new Promise(() => {}),
    WebSocket:class {
      static OPEN = 1;
      constructor() { this.readyState = 1; socket = this; }
    },
  };
  vm.runInNewContext(script("pages/admin_control"),context);
  context.render = () => {};
  socket.onopen();
  return {context,socket,el};
}

test("registration totals count each player once across busts and re-entries", () => {
  const {context,socket,el} = controlRoom();
  el("register-card").style = {};
  context.render = () => vm.runInContext("renderRegistration(state)",context);
  const update = (revision,unique_players,total_entries,players_remaining) => {
    socket.onmessage({data:JSON.stringify({id:1,revision,registration_open:true,
      unique_players,total_entries,players_remaining})});
    return el("registration-count").textContent;
  };
  assert.equal(update(1,0,0,0),"0 registered · 0 entries");
  assert.equal(update(2,1,1,1),"1 registered · 1 entry");
  assert.equal(update(3,2,2,2),"2 registered · 2 entries");
  assert.equal(update(4,2,2,1),"2 registered · 2 entries");
  assert.equal(update(5,2,3,2),"2 registered · 3 entries");
  assert.equal(update(4,2,2,1),"2 registered · 3 entries");
});

test("a late HTTP action cannot overwrite a newer socket frame or cross a reconnect", async () => {
  const {context,socket} = controlRoom();
  const delayed = Promise.withResolvers();
  const action = context.act(() => delayed.promise);
  socket.onmessage({data:JSON.stringify({id:1,revision:7})});
  delayed.resolve({id:1,revision:6});
  await action;
  assert.equal(vm.runInContext("state.revision",context),7);
  const old = context.act(async () => ({id:1,revision:8}));
  socket.onopen();
  socket.onmessage({data:JSON.stringify({id:1,revision:0})});
  await old;
  assert.equal(vm.runInContext("state.revision",context),0);
});

test("a failed chip save stops the deal preview", async () => {
  const {context,socket,el} = controlRoom();
  socket.onmessage({data:JSON.stringify({id:1,revision:0,players:[{alive:true,player_id:1}]})});
  Object.assign(el("chips-1"),{value:"100",validity:{}});
  let error;
  context.showError = (_,e) => {error=e;};
  context.post = async () => {throw Error("save failed");};
  context.api = () => assert.fail("unexpected deal request");
  await context.showDeal();
  assert.equal(error.message,"save failed");
});
