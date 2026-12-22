// Unit tests for the settle-up panel helpers in static/app.js.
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
  location: { pathname: "/admin/cash" },
  URLSearchParams,
};
sandbox.window = {
  addEventListener() {},
  dispatchEvent() {},
  matchMedia: () => ({ matches: false }),
  navigator: sandbox.navigator,
};
vm.createContext(sandbox);
vm.runInContext(readFileSync(appJs, "utf8"), sandbox, { filename: "app.js" });

const { settleParams, settlePanelHTML, combinedNetsHTML } = sandbox;

test("settleParams omits defaults and carries host/absorb", () => {
  assert.equal(settleParams("minimised", null, false), "");
  assert.equal(settleParams("minimised", 7, false), "?host_player_id=7");
  assert.equal(
    settleParams("host_bank", 7, false),
    "?mode=host_bank&host_player_id=7",
  );
  assert.equal(
    settleParams("minimised", 7, true),
    "?host_player_id=7&absorb_residual=1",
  );
});

test("settle panel skeleton namespaces every control by prefix", () => {
  const html = settlePanelHTML("cash");
  for (const part of ["mode", "host", "absorb", "nets", "transfers",
                      "status", "generate", "mail", "download", "text"]) {
    assert.ok(html.includes(`id="cash-settle-${part}"`), part);
  }
  assert.ok(html.includes("settleGenerate('cash')"));
  assert.ok(html.includes("settleCopyRecap('cash')"));
});

test("combinedNetsHTML shows tournament, cash and combined nets", () => {
  const html = combinedNetsHTML([
    { name: "Ann <b>", tournament_net_cents: 7500, cash_net_cents: -2000,
      combined_net_cents: 5500 },
    { name: "Ben", tournament_net_cents: -500, cash_net_cents: 2000,
      net_cents: 1500 },
  ]);
  assert.ok(html.includes("Tournament"));
  assert.ok(html.includes("Ann &lt;b&gt;"), "names are escaped");
  assert.ok(html.includes("$75"));
  assert.ok(html.includes("-$20"));
  assert.ok(html.includes("<b>$55</b>"));
  assert.ok(html.includes("<b>$15</b>"), "settle-view net_cents works too");
  assert.equal(combinedNetsHTML([]), "No players yet.");
});

test("cash payout list shows gross amounts and defers to existing net payments", () => {
  const players = [{name:"<Ann>",prize_cents:30000,bounty_cents:5000,bounty_paid_cents:2500,due_cents:32500}];
  const html = sandbox.cashPayoutHTML({players});
  assert.ok(html.includes("Mark $325 paid"));
  assert.ok(html.includes("Bounties paid $25 of $50"));
  assert.ok(html.includes("&lt;Ann&gt;"));
  assert.ok(!sandbox.cashPayoutHTML({players,net_started:true}).includes("payCash("));
});
