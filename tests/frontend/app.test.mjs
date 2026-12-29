// Unit tests for the pure helpers in ui/app.ts, loaded in a vm
// context with just enough DOM stubbed for the file's top-level code
// (favicon link, service-worker registration guard, install prompt).
import { test } from "node:test";
import assert from "node:assert/strict";
import { script } from "./assets.mjs";
import vm from "node:vm";

const appJs = script("app");
const sandbox = {
  console,
  document: {
    createElement: () => ({}),
    head: { appendChild() {} },
    getElementById: () => null,
  },
  navigator: { userAgent: "node-test", platform: "test", maxTouchPoints: 0 },
  location: { pathname: "/clock/7" },
};
sandbox.window = {
  addEventListener() {},
  dispatchEvent() {},
  matchMedia: () => ({ matches: false }),
  navigator: sandbox.navigator,
};
vm.createContext(sandbox);
vm.runInContext(appJs, sandbox, { filename: "app.js" });

const {
  esc, money, chips, mmss, hms, blindsText, dollarsToCents, centsToDollars,
  durationText, cashDurationText, hoursText, hourlyText,
  seatText, seatMatches, seatLookupText, seatTableRoster, seatPosition, qrSvgUrl,
  registrationText, pathId, playerCSV, parseCSV,
  eventSoundMode, eventSoundPlan, castDeviceLabel, castCurrentText,
} = sandbox;

test("esc escapes HTML metacharacters", () => {
  assert.equal(esc(`<a href="x">'&'</a>`), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
  assert.equal(esc(null), "");
  assert.equal(esc(42), "42");
});

test("money formats cents, omitting whole dollars", () => {
  assert.equal(money(0), "$0");
  assert.equal(money(10000), "$100");
  assert.equal(money(12345), "$123.45");
  assert.equal(money(5), "$0.05");
  assert.equal(money(-250), "-$2.50");
  assert.equal(money(123456700), "$1,234,567");
});

test("chips, mmss, hms and duration formatting", () => {
  assert.equal(chips(25000), "25,000");
  assert.equal(chips(0), "0");
  assert.equal(mmss(0), "0:00");
  assert.equal(mmss(65), "1:05");
  assert.equal(mmss(-5), "0:00");
  assert.equal(hms(3661), "1:01:01");
  assert.equal(hms(59.2), "0:01:00");
  assert.equal(durationText(1200), "20 min");
  assert.equal(durationText(90), "1:30");
});

test("cash duration, hours and hourly formatting", () => {
  assert.equal(cashDurationText(0), "0:00:00");
  assert.equal(cashDurationText(3661.9), "1:01:01");
  assert.equal(cashDurationText(-5), "0:00:00");
  assert.equal(cashDurationText(null), "0:00:00");
  assert.equal(hoursText(5400), "1.5 h");
  assert.equal(hoursText(0), "0.0 h");
  assert.equal(hourlyText(1250), "$12.50/h");
  assert.equal(hourlyText(-500), "-$5/h");
  assert.equal(hourlyText(0), "$0/h");
  assert.equal(hourlyText(null), "—");
  assert.equal(hourlyText(undefined), "—");
});

test("blindsText covers breaks and antes", () => {
  assert.equal(blindsText(null), "—");
  assert.equal(blindsText({ is_break: true }), "Break");
  assert.equal(blindsText({ small_blind: 100, big_blind: 200, ante: 0 }), "100 / 200");
  assert.equal(
    blindsText({ small_blind: 100, big_blind: 200, ante: 25 }),
    "100 / 200  ·  ante 25",
  );
});

test("dollars/cents conversion", () => {
  assert.equal(dollarsToCents("12.34"), 1234);
  assert.equal(dollarsToCents(""), 0);
  assert.equal(dollarsToCents("-10.1"), -1010);
  for (const bad of ["abc","10abc","1,000.00","25,50","1.005","1e5","$100"]) {
    assert.throws(() => dollarsToCents(bad));
  }
  assert.equal(centsToDollars(1234), "12.34");
});

test("seat and registration text", () => {
  const t = { options: { seats_per_table: 9 } };
  assert.equal(seatText(t, { alive: true, seat: 1 }), "T1 · S1");
  assert.equal(seatText(t, { alive: true, seat: 10 }), "T2 · S1");
  assert.equal(seatText(t, { alive: false, seat: 3 }), "");
  assert.equal(registrationText({ registration_open: false }), "Registration closed");
  assert.equal(
    registrationText({ registration_open: true, registration_until_level: -1 }),
    "Registration closes at start",
  );
  assert.equal(
    registrationText({ registration_open: true, registration_until_level: 4 }),
    "Registration open through level 4",
  );
});

test("seat lookup search and labels", () => {
  const ann = { name: "Ann Example", nickname: "Ace" };
  assert.equal(seatMatches(ann, ""), true);
  assert.equal(seatMatches(ann, "  ann "), true);
  assert.equal(seatMatches(ann, "ACE"), true);
  assert.equal(seatMatches(ann, "ben"), false);
  assert.equal(
    seatLookupText({ alive: true, table: 2, seat: 3 }, 9),
    "Table 2 · Seat 3",
  );
  assert.equal(
    seatLookupText({ alive: true, table: null, seat: null }, 9),
    "Entered · seat not drawn yet — see the host",
  );
  assert.equal(
    seatLookupText({ alive: true, table: null, seat: null }, 0),
    "Entered · seating is off for this tournament",
  );
  assert.equal(
    seatLookupText({ alive: false, finish_position: 4 }, 9),
    "Out · finished 4",
  );
  assert.equal(seatLookupText({ alive: false, finish_position: null }, 9), "Out");
  assert.equal(
    qrSvgUrl("/seat/7", "https:"),
    "/api/qr.svg?path=%2Fseat%2F7&scheme=https",
  );
  assert.equal(
    qrSvgUrl("/seat/7", "http:"),
    "/api/qr.svg?path=%2Fseat%2F7&scheme=http",
  );
});

test("visual table roster groups seats and keeps open seats", () => {
  const players = [
    { name: "Ann", alive: true, table: 1, seat: 1 },
    { name: "Ben", alive: true, table: 1, seat: 3 },
    { name: "Cid", alive: true, table: 3, seat: 2 },
    { name: "Dee", alive: false, table: null, seat: null },
    { name: "Eli", alive: true, table: null, seat: null },
  ];
  const tables = seatTableRoster(players, 4);
  assert.equal(tables.length, 3);
  assert.equal(tables.map(t => t.seated).join(","), "2,0,1");
  assert.equal(tables[0].seats[0].player.name, "Ann");
  assert.equal(tables[0].seats[1].player, null);
  assert.equal(tables[0].seats[2].player.name, "Ben");
  assert.equal(tables[2].seats[1].player.name, "Cid");
  // Seating off, and nobody seated yet: no visual table.
  assert.equal(seatTableRoster(players, 0).length, 0);
  assert.equal(seatTableRoster(players.slice(3), 9).length, 0);
});

test("seat positions go clockwise from the top, inside the box", () => {
  const top = seatPosition(1, 9);
  assert.ok(Math.abs(top.x - 50) < 0.001 && top.y < 50);
  // Clockwise: seat 2 is right of top, the last seat left of it.
  assert.ok(seatPosition(2, 9).x > 50);
  assert.ok(seatPosition(9, 9).x < 50);
  for (let size = 2; size <= 12; size++) {
    for (let seat = 1; seat <= size; seat++) {
      const { x, y } = seatPosition(seat, size);
      assert.ok(x > 5 && x < 95 && y > 5 && y < 95, `${size}-max seat ${seat}`);
    }
  }
  // Heads-up seats face each other.
  assert.ok(seatPosition(2, 2).y > 50);
});

test("pathId takes the last path segment", () => {
  assert.equal(pathId(), "7");
});

test("parseCSV parses a basic roster with defaults", () => {
  const out = parseCSV("name,email,created_at\nAnn,ann@example.com,1700000000\nBen,,1700000001\n");
  assert.equal(out.format, "poker-clock");
  assert.equal(out.players.length, 2);
  assert.deepEqual(
    { ...out.players[0] },
    {
      id: 1, name: "Ann", nickname: "", email: "ann@example.com",
      notes: "", active: true, created_at: 1700000000,
    },
  );
  assert.equal(out.players[1].active, true);
});

test("parseCSV handles quoting, embedded commas/newlines and CRLF", () => {
  const csv =
    'name,notes,active,created_at\r\n"Ann ""A""","line one\nline two, with comma",false,1700000000\r\n';
  const out = parseCSV(csv);
  assert.equal(out.players[0].name, 'Ann "A"');
  assert.equal(out.players[0].notes, "line one\nline two, with comma");
  assert.equal(out.players[0].active, false);
});

test("parseCSV strips spreadsheet formula prefixes on import", () => {
  const out = parseCSV("name,notes,created_at\nAnn,'=SUM(A1:A2),1700000000\n");
  assert.equal(out.players[0].notes, "=SUM(A1:A2)");
});

test("parseCSV rejects bad headers and malformed rows", () => {
  assert.throws(() => parseCSV("email\na@b.c\n"), /header/);
  assert.throws(() => parseCSV("name,name\nAnn,Ann\n"), /header/);
  assert.throws(() => parseCSV("name,shoe_size\nAnn,13\n"), /header/);
  assert.throws(() => parseCSV('name\n"Ann\n'), /Unclosed quote/);
  assert.throws(() => parseCSV('name\n"Ann"x\n'), /Unexpected text/);
  assert.throws(() => parseCSV("name,active\nAnn,maybe\n"), /row 2/);
  assert.throws(() => parseCSV("name,created_at\nAnn,-1\n"), /row 2/);
  assert.throws(() => parseCSV("name,email\nAnn\n"), /row 2/);
  assert.equal(parseCSV("name\n\n").players.length, 0);
});

test("playerCSV round-trips through parseCSV, neutralising formulas", () => {
  const players = [
    {
      name: 'Ann "A"', nickname: "Ace", email: "ann@example.com",
      notes: "=SUM(A1:A2)", active: true, created_at: 1700000000,
    },
    {
      name: "Ben, Jr.", nickname: "", email: "",
      notes: "multi\nline", active: false, created_at: 1700000001,
    },
  ];
  const csv = playerCSV(players);
  assert.ok(csv.startsWith("name,nickname,email,notes,active,created_at\r\n"));
  const out = parseCSV(csv);
  assert.equal(out.players.length, 2);
  for (let i = 0; i < players.length; i++) {
    for (const key of ["name", "nickname", "email", "notes", "active", "created_at"]) {
      assert.deepEqual(out.players[i][key], players[i][key], `player ${i} ${key}`);
    }
  }
});


test("eventSoundMode defaults and legacy migration", () => {
  assert.equal(eventSoundMode({}, "winner"), "tone_voice");
  assert.equal(eventSoundMode({ sounds: { winner: 3 } }, "winner"), "custom_voice");
  assert.equal(
    eventSoundMode({ sounds: { winner: 3 }, sound_voice_mode: "sound_only" }, "winner"),
    "custom",
  );
  assert.equal(
    eventSoundMode({ sounds: { winner: 3 }, sound_modes: { winner: "voice" } }, "winner"),
    "voice",
  );
  assert.equal(
    eventSoundMode({ sound_modes: { winner: "bogus" } }, "winner"),
    "tone_voice",
  );
});

test("eventSoundPlan applies mode channels and screen master gates", () => {
  const options = {
    sounds: { winner: 3, bubble: 4 },
    sound_modes: {
      level_change: "tone_voice",
      warning_60: "tone",
      bubble: "voice",
      winner: "custom",
      heads_up: "custom_voice",
      hand_for_hand: "off",
    },
  };
  const both = { soundOn: true, voiceOn: true, hasTone: true, hasSpeech: true };
  // Spread into this realm's objects for deepEqual.
  const plan = (event, gates) => ({ ...eventSoundPlan(options, event, gates) });
  assert.deepEqual(plan("level_change", both),
    { mode: "tone_voice", customId: null, tone: true, custom: false, voice: true });
  // tone_voice on a speech-only trigger keeps the old no-tone behaviour.
  assert.deepEqual(plan("registration_closing", { ...both, hasTone: false }),
    { mode: "tone_voice", customId: null, tone: false, custom: false, voice: true });
  // Explicit tone-only beeps even without a historical tone.
  assert.equal(plan("warning_60", { ...both, hasTone: false }).tone, true);
  assert.equal(plan("warning_60", both).voice, false);
  // Voice-only is silent when this screen has Sound on but Voice off.
  assert.deepEqual(plan("bubble", { soundOn: true, voiceOn: false, hasSpeech: true }),
    { mode: "voice", customId: 4, tone: false, custom: false, voice: false });
  assert.equal(plan("bubble", both).voice, true);
  assert.equal(plan("bubble", both).custom, false);
  // Custom needs Sound; custom_voice also needs Voice for speech.
  assert.deepEqual(plan("winner", { soundOn: false, voiceOn: true, hasSpeech: true }),
    { mode: "custom", customId: 3, tone: false, custom: false, voice: false });
  assert.equal(plan("winner", both).custom, true);
  assert.equal(plan("winner", both).voice, false);
  // heads_up is custom_voice but has no assignment: tone fallback + voice.
  assert.deepEqual(plan("heads_up", both),
    { mode: "custom_voice", customId: null, tone: true, custom: false, voice: true });
  assert.deepEqual(plan("hand_for_hand", both),
    { mode: "off", customId: null, tone: false, custom: false, voice: false });
  // Warnings historically had no speech: tone_voice stays tone-only
  // there, while voice/custom+voice opt into spoken warnings.
  const warning = { soundOn: true, voiceOn: true, hasTone: true, hasSpeech: false };
  assert.equal(plan("warning_60", warning).voice, false);
  assert.equal(plan("warning_60", warning).tone, true);
  const spokenWarning = {
    sounds: { warning_60: 9 },
    sound_modes: { warning_60: "custom_voice" },
  };
  assert.equal({ ...eventSoundPlan(spokenWarning, "warning_60", warning) }.voice, true);
  assert.equal(
    { ...eventSoundPlan({ sound_modes: { warning_60: "voice" } }, "warning_60", warning) }.voice,
    true,
  );
  // Paused level advance: tone suppressed, voice still speaks.
  assert.deepEqual(plan("level_change", { ...both, toneAllowed: false }),
    { mode: "tone_voice", customId: null, tone: false, custom: false, voice: true });
});

test("cast picker labels", () => {
  // The endpoint is always rendered: name/model are
  // attacker-controlled mDNS TXT, so the host:port is what lets
  // the host spot a spoofed "Living Room TV".
  assert.equal(
    castDeviceLabel({ name: "Living Room TV", model: "Chromecast", video: true, host: "192.168.1.50", port: 8009 }),
    "Living Room TV (Chromecast) — 192.168.1.50:8009");
  assert.equal(
    castDeviceLabel({ name: "Chromecast", model: "Chromecast", video: true, host: "10.0.0.7", port: 8009 }),
    "Chromecast — 10.0.0.7:8009");
  assert.equal(
    castDeviceLabel({ name: "Kitchen", model: "Google Home Mini", video: false, host: "192.168.1.51", port: 8009 }),
    "Kitchen (Google Home Mini) — 192.168.1.51:8009 — audio only");
  assert.equal(
    castDeviceLabel({ name: "Den", model: null, video: null, host: "fd00::5", port: 8009 }),
    "Den — [fd00::5]:8009");
  assert.equal(castCurrentText(null), "Not casting.");
  assert.equal(
    castCurrentText({ device_name: "Living Room TV", tournament_id: 3, host: "192.168.1.50", port: 8009 }),
    "Casting the clock to Living Room TV (192.168.1.50:8009).");
  assert.equal(
    castCurrentText({ device_name: "Living Room TV", tournament_id: null, host: "192.168.1.50", port: 8009 }),
    "Casting the TV picker to Living Room TV (192.168.1.50:8009).");
  assert.equal(
    castCurrentText({ device_name: "Living Room TV", tournament_id: null, url: "http://192.168.1.10:3001/promotions?cast=1", host: "192.168.1.50", port: 8009 }),
    "Casting the promotion board to Living Room TV (192.168.1.50:8009).");
});

test("Cast picker sends the selected TV audio settings for either target", async () => {
  const nodes = {};
  const el = key => nodes[key] ??= {};
  const ctx = {
    ...sandbox,
    document: {...sandbox.document, getElementById:id => el(id.replace(/^cast-[^-]+-/, ""))},
  };
  vm.runInNewContext(appJs,ctx);
  ctx.api = async () => ({devices:[{id:"screen",name:"TV"}],tournaments:[]});
  let sent;
  ctx.post = async (url, body) => { sent = {url,...body}; return {url:"test"}; };
  const root = {querySelectorAll: () => []};
  await ctx.renderCastPicker(root, {tournamentId:7});
  el("device").value = "screen";
  el("sound").checked = true;
  el("voice").checked = false;
  await el("start").onclick();
  assert.deepEqual(sent,{url:"/api/cast/start",device:"screen",tournament_id:7,sound:true,voice:false});
  await ctx.renderCastPicker(root);
  el("tournament").value = "tv";
  el("voice").checked = true;
  await el("start").onclick();
  assert.deepEqual(sent,{url:"/api/cast/start",device:"screen",tv:true,sound:true,voice:true});
});

test("search matches accents, partial names and nicknames in any order", () => {
  const name = sandbox.playerLabel({name:"Zoë Martínez", nickname:"Pocket Aces"});
  assert.equal(sandbox.searchMatches(name," ACES  zoe  mart"), true);
  assert.equal(sandbox.searchMatches(name,"ace bob"), false);
  assert.equal(sandbox.seatMatches({name:"José"}, "jose"), true);
});

test("list search respects the ten-item cutoff and survives replacement rows", () => {
  let refresh, bar;
  const ctx = {
    ...sandbox,
    document:{...sandbox.document, createElement:() => ({
      setAttribute(){}, append(input,count){ this.input=input; this.count=count; }
    })},
    MutationObserver: class { constructor(fn){ refresh=fn; } observe(){} }
  };
  vm.runInNewContext(appJs,ctx);
  const row = i => ({dataset:{searchKey:"Player " + i},querySelector:()=>null});
  let rows = Array.from({length:10},(_,i)=>row(i));
  const scrollBox = {scrollTop:400};
  const target = {dataset:{search:"players"}, before(node){bar=node;},
    querySelectorAll:selector => selector === "table" ? [{parentElement:scrollBox}] : rows};
  ctx.initSearch({querySelectorAll:()=>[target]});
  assert.equal(bar.hidden,true);
  rows.push(row(10));
  refresh();
  assert.equal(bar.hidden,false);
  bar.input.value="10";
  bar.input.oninput();
  assert.equal(scrollBox.scrollTop,0);
  assert.equal(bar.count.textContent,"1 of 11");
  rows = rows.map((_,i)=>row(i));
  refresh();
  assert.equal(rows[0].hidden,true);
  assert.equal(rows[10].hidden,false);
  rows.pop();
  refresh();
  assert.equal(bar.hidden,true);
  assert.equal(rows.some(r=>r.hidden),false);
});

test("a long select excludes empty and disabled choices and keeps the existing value", () => {
  let refresh, find;
  const ctx = {...sandbox,MutationObserver:class {constructor(fn){refresh=fn;} observe(){}}};
  vm.runInNewContext(appJs,ctx);
  const select = {
    tagName:"SELECT",dataset:{search:"players"},value:"4",after(button){find=button;},
    options:[{value:""},{value:"inactive",disabled:true},...Array.from({length:10},(_,i)=>({value:String(i)}))]
  };
  ctx.initSearch({querySelectorAll:()=>[select]});
  assert.equal(find.hidden,true);
  select.options.push({value:"10"});
  refresh();
  assert.equal(find.hidden,false);
  select.disabled=true;
  refresh();
  assert.equal(find.hidden,true);
  assert.equal(select.value,"4");
});

test("regular eliminations skip attribution while bounty games ask who won", () => {
  const control = script("pages/admin_control");
  const code = control.slice(control.indexOf("function openBust("),control.indexOf("function closeBust("));
  let recorded, opened=false;
  const list = {};
  const ctx = {...sandbox, state:{players:[{player_id:1,name:"Pat",alive:true},
      {player_id:2,name:"Alex",nickname:"Ace",alive:true}],options:{},bounty_cents:0},
    document:{querySelector:()=>null,getElementById:id=>id==="hunter-list"?list:{showModal(){opened=true;}}},
    confirmBust:hunter=>{recorded=[ctx.bustVictim,hunter];}};
  vm.runInNewContext(code,ctx);
  ctx.openBust(1);
  assert.deepEqual(recorded,[1,null]);
  assert.equal(opened,false);
  ctx.state.bounty_cents=500;
  ctx.openBust(1);
  assert.equal(opened,true);
  assert.match(list.innerHTML,/Alex \(Ace\)/);
  assert.doesNotMatch(list.innerHTML,/Pat/);
  assert.match(list.innerHTML,/Nobody/);
  ctx.state.options.progressive=true;
  ctx.openBust(1);
  assert.doesNotMatch(list.innerHTML,/Nobody/);
});

test("tournament dates follow the host's local day and preserve the scheduled date", () => {
  const original = process.env.TZ;
  try {
    process.env.TZ = "America/Toronto";
    const evening = new Date("2026-12-22T00:57:07Z");
    assert.equal(sandbox.localDate(evening), "2026-12-21");
    assert.equal(sandbox.localDate(new Date("2026-12-22T05:00:00Z")), "2026-12-22");
    assert.equal(sandbox.localDate(new Date("2026-07-01T03:59:59Z")), "2026-06-30");
    const event = { scheduled_at: "2026-12-22", finished_at: evening.getTime() / 1000 };
    assert.match(sandbox.tournamentDate(event), /Finished 2026-12-21.*Scheduled 2026-12-22/);
    assert.equal(sandbox.tournamentDate({ ...event, finished_at: null }), "Scheduled 2026-12-22");
    assert.equal(sandbox.tournamentDate({ ...event, scheduled_at: "2026-12-21" }), "Finished 2026-12-21");
    assert.equal(sandbox.tournamentDate({ scheduled_at: "<test>" }), "Scheduled &lt;test&gt;");
    process.env.TZ = "Asia/Tokyo";
    assert.equal(sandbox.localDate(new Date("2026-12-31T15:01:00Z")), "2027-01-01");
  } finally {
    if (original === undefined) delete process.env.TZ;
    else process.env.TZ = original;
  }
});

test("the admin form sets the local date before loading profiles and preserves edits", async () => {
  const fields = {};
  const getElementById = id => fields[id] ??= { addEventListener() {}, selectedIndex: -1 };
  const ctx = {
    document: { getElementById }, nav: () => "", localDate: () => "2026-12-21",
    loadFeatures: async () => ({seasons: false}),
    api: async () => ({ profiles: [], tournaments: [] }),
    showError: (_, error) => { throw error; },
  };
  vm.runInNewContext(script("pages/admin_tournaments"), ctx);
  assert.equal(fields["f-date"].value, "2026-12-21");
  fields["f-date"].value = "2027-01-09";
  await ctx.loadForm();
  assert.equal(fields["f-date"].value, "2027-01-09");
});

test("money requests suppress double-clicks and reuse the receipt after a lost response", async () => {
  const requests = [];
  const {promise, reject} = Promise.withResolvers();
  const context = {...sandbox, crypto:globalThis.crypto, fetch:async (path, init) => {
    requests.push(JSON.parse(init.body));
    if (requests.length === 1) return promise;
    return {ok:true, json:async () => ({transaction_id:4})};
  }};
  vm.runInNewContext(appJs, context);
  const send = () => context.submitMoney("/txns", {amount_cents:123}, () => true);
  const first = send();
  await send();
  assert.equal(requests.length, 1);
  reject(Error("lost response"));
  await assert.rejects(first, /lost/);
  await send();
  await send();
  assert.match(requests[0].operation_id, /^[0-9a-f]{32}$/);
  assert.equal(requests[0].operation_id, requests[1].operation_id);
  assert.notEqual(requests[1].operation_id, requests[2].operation_id);
});

test("a confirmation arriving after switching players cannot resubmit", async () => {
  let current = true;
  const context = {...sandbox, crypto:globalThis.crypto, fetch:async () => {
    current = false;
    return {ok:false, status:409, json:async () => ({requires_confirmation:true,warnings:["limit"]})};
  }, confirm:() => assert.fail("stale confirmation")};
  vm.runInNewContext(appJs, context);
  await context.submitMoney("/txns", {amount_cents:123}, () => current);
});

test("sidebar nav renders grouped sections, active state and module gating", () => {
  const ctx = {...sandbox, window: { ...sandbox.window, __features: {
    tournaments: true, cash: true, credit: false, seasons: true, casting: true, mixed: true,
  } }};
  vm.runInNewContext(appJs, ctx);
  const html = ctx.nav("Tournaments");
  assert.match(html, /class="app-topbar"/);
  assert.match(html, /class="app-menu-btn"[^>]*aria-controls="app-sidebar"/);
  assert.match(html, /class="sb-link active" href="\/admin\/tournaments"[^>]*aria-current="page"/);
  assert.match(html, /href="\/admin\/cash\/drawer"/);
  assert.match(html, /href="\/admin\/credit"[^>]*hidden/);
  ctx.window.__features.credit = true;
  const withCredit = ctx.nav("Credit");
  assert.match(withCredit, /class="sb-link active" href="\/admin\/credit"[^>]*aria-current="page"/);
  assert.doesNotMatch(withCredit, /href="\/admin\/credit"[^>]*hidden/);
});
