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
    AudioContext:class {
      state="running"; async resume() {}
      createOscillator() {return {frequency:{},connect:g=>g,start(){},stop(){}};}
      createGain() {return {connect(){},gain:{setValueAtTime(){},exponentialRampToValueAtTime(){}}};}
    },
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

test("TV media chime and warning play independently of speech and Web Audio", async () => {
  const clips = [];
  const {ctx, flags, el} = await clock("?sound=1&voice=1&cast=1", {
    speechSynthesis:null, AudioContext:undefined, Blob,
    URL:{createObjectURL:blob=>blob},
    Audio:class {async play(){ clips.push(this.src); } pause(){}},
  });
  assert.equal(flags(),1);
  assert.equal(el("voice").textContent,"Voice unavailable");
  assert.equal(el("sound").textContent,"Sound on");
  ctx.tone(440,.25);
  ctx.toggleSound();
  ctx.tone(440,.25);
  assert.equal(clips.length,2);
  for (const [i, size] of [4800,4000].entries()) {
    const wave = Buffer.from(await clips[i].arrayBuffer());
    assert.equal(wave.toString("ascii",0,4),"RIFF");
    assert.equal(wave.readUInt32LE(40),size);
    assert.equal(wave.length,44+size);
    assert.ok(wave.subarray(44).some(sample=>sample!==128));
  }
});

test("TV retries a released screen lock only while visible", async () => {
  let release, retry, count=0;
  const {ctx} = await clock("",{
    document:{visibilityState:"visible",addEventListener(){},getElementById(){return {};}},
    navigator:{wakeLock:{async request(){
      count++;
      return {addEventListener(_,f){release=f;}};
    }}},
    clearTimeout(){}, setTimeout(f){retry=f;}
  });
  assert.equal(count,1);
  release();
  await retry();
  assert.equal(count,2);
  ctx.document.visibilityState="hidden";
  release();
  await ctx.keepAwake();
  assert.equal(count,2);
});
