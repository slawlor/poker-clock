// The 11 custom-sound events are spelled in three places: the
// backend list (src/db.rs SOUND_EVENTS), the setup selects
// (static/structure.js) and the clock trigger points
// (static/clock.html). Guard against drift between them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (path) => readFileSync(join(root, path), "utf8");

const EVENTS = [
  "level_change", "break_start", "break_end", "warning_60",
  "warning_10", "registration_closing", "bubble", "in_the_money",
  "heads_up", "hand_for_hand", "winner",
];

test("backend, setup UI and clock agree on the sound events", () => {
  const db = read("src/db.rs");
  const structure = read("static/structure.js");
  const clock = read("static/clock.html");
  for (const event of EVENTS) {
    assert.ok(db.includes(`"${event}"`), `db.rs lists ${event}`);
    assert.ok(structure.includes(`"${event}"`), `structure.js offers ${event}`);
    assert.ok(
      clock.includes(`"${event}"`),
      `clock.html fires ${event}`,
    );
  }
});

test("clock preloads custom sounds and falls back to tones", () => {
  const clock = read("static/clock.html");
  assert.ok(clock.includes("preloadCustomSounds()"), "preloads assigned sounds");
  assert.ok(clock.includes('"/api/sounds/"'), "serves from the sound library");
  assert.ok(clock.includes("sound_only"), "honours the voice mode");
});
