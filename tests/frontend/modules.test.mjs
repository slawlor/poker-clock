// Module-gating UI regressions (Dec 21 audit M1/M5/L5): pages
// must not fetch or render a disabled module's surfaces. These
// are source checks in the style of sounds.test.mjs — the pages
// are inline scripts with no DOM harness, so pin the gating
// shape that the audit found missing.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (path) => readFileSync(join(root, path), "utf8");

test("new tournament form gates the seasons fetch and field", () => {
  const page = read("static/admin_tournaments.html");
  // The season picker starts hidden and is only shown/fetched
  // when the seasons module is enabled; an unconditional
  // /api/seasons fetch 404s with seasons off and used to break
  // the whole form.
  assert.match(page, /id="season-field" hidden/);
  assert.match(page, /features\.seasons \? api\("\/api\/seasons"\)/);
  assert.doesNotMatch(
    page,
    /Promise\.all\(\[api\("\/api\/profiles"\), api\("\/api\/seasons"\)\]\)/,
  );
  // Form and list failures are reported separately, so one
  // cannot overwrite the other depending on race order.
  assert.match(page, /loadForm\(\)\.catch/);
  assert.match(page, /load\(\)\.catch/);
});

test("player page hides tournament cards and points by module", () => {
  const page = read("static/player.html");
  assert.match(page, /id="summary-card" hidden/);
  assert.match(page, /id="history-card" hidden/);
  assert.match(page, /loadFeatures\(\)/);
  assert.match(page, /features\.tournaments/);
  assert.match(page, /features\.seasons \? stat\(s\.points, "Points"\)/);
});

test("cash-only dashboard shows a cash card", () => {
  const page = read("static/index.html");
  assert.match(page, /id="cash-card" hidden/);
  assert.match(page, /api\("\/api\/cash\/sessions"\)/);
});

test("data page drops export scopes for disabled modules", () => {
  const page = read("static/admin_data.html");
  assert.match(page, /scopeModules/);
  assert.match(page, /loadFeatures\(\)\.then\(features => \{/);
});

test("feature fetch failure falls back to defaults, not {}", () => {
  const app = read("static/app.js");
  assert.match(app, /FEATURE_DEFAULTS/);
  assert.match(
    app,
    /tournaments: true, cash: true, credit: false,\s+seasons: true, casting: true, mixed: true/,
  );
  assert.doesNotMatch(app, /window\.__features = \{\}/);
});
