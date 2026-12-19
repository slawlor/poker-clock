// Unit tests for the pure helpers in static/app.js, loaded in a vm
// context with just enough DOM stubbed for the file's top-level code
// (favicon link, service-worker registration guard, install prompt).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const appJs = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "static", "app.js");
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
vm.runInContext(readFileSync(appJs, "utf8"), sandbox, { filename: "app.js" });

const {
  esc, money, chips, mmss, hms, blindsText, dollarsToCents, centsToDollars,
  durationText, seatText, registrationText, pathId, playerCSV, parseCSV,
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
  assert.equal(dollarsToCents("abc"), 0);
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
