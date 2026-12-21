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

const { settleParams, settlePanelHTML } = sandbox;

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
