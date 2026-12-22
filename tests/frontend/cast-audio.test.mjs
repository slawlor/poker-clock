import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const script = name => readFileSync(new URL("../../static/" + name, import.meta.url), "utf8")
  .split("<script>")[1].split("</script>")[0];

async function clock(search, overrides = {}) {
  const nodes = {};
  const el = id => nodes[id] ??= { classList: {remove() {}, add() {}} };
  const ctx = {
    document: {getElementById:el, addEventListener() {}},
    navigator:{}, location:{search}, URLSearchParams,
    addEventListener() {}, setInterval() {}, WebSocket:class {},
    matchMedia:()=>({matches:false}), pathId:()=>1,
    AudioContext:class {state="running"; async resume() {}},
    SpeechSynthesisUtterance:class {},
    speechSynthesis:{getVoices:()=>[], speak() {}, cancel() {}},
    ...overrides,
  };
  ctx.window = ctx;
  vm.runInNewContext(script("clock.html"), ctx);
  await new Promise(resolve => setImmediate(resolve));
  return {ctx, el, flags:()=>vm.runInContext('Number(sound) + 2 * Number(voice)', ctx)};
}

test("Cast audio is optional, per-channel and only applied on page load", async () => {
  assert.equal((await clock("")).flags(), 0);
  assert.equal((await clock("?sound=1")).flags(), 1);
  assert.equal((await clock("?voice=1")).flags(), 2);
  const {ctx,flags,el} = await clock("?sound=1&voice=1&cast=123");
  assert.equal(flags(),3);
  assert.equal(el("bug-sound").textContent,"Sound on");
  assert.equal(el("voice").textContent,"Voice on");
  ctx.toggleSound();
  ctx.toggleVoice();
  ctx.connect();
  assert.equal(flags(),0);
});

test("a pending autoplay attempt cannot undo a manual sound choice", async () => {
  let resume;
  const {ctx,flags,el} = await clock("?sound=1&voice=1", {
    AudioContext:class {
      state="running";
      resume() { return resume ? Promise.resolve() : new Promise(r => {resume=r;}); }
    },
    speechSynthesis:{getVoices:()=>[], speak:u=>u.onerror({error:"not-allowed"})},
    eventSoundPlan:()=>({}),
  });
  assert.equal(flags(),0);
  assert.equal(el("sound").textContent,"Enable sound");
  assert.equal(el("bug-voice").textContent,"Enable voice");
  await ctx.toggleSound();
  assert.equal(flags(),1);
  ctx.toggleSound();
  resume();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(flags(),0);
});

test("TV picker passes only enabled audio flags to the clock", () => {
  const ctx = {
    document:{getElementById:()=>({})}, URLSearchParams, esc:String,
    location:{search:"?voice=1&sound=1&cast=123&extra=abc"},
    api:()=>new Promise(()=>{}), setInterval() {},
  };
  vm.runInNewContext(script("tv.html"),ctx);
  assert.match(ctx.tvItem({id:7},""), /href="\/clock\/7\?sound=1&amp;voice=1"/);
});
