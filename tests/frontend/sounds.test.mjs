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
  assert.ok(clock.includes("eventSoundPlan("), "resolves per-event modes");
  assert.ok(!clock.includes("sound_voice_mode"), "legacy global mode is gone");
});

test("setup offers every sound mode and copy buttons exist", () => {
  const structure = read("static/structure.js");
  for (const mode of ["off", "tone", "voice", "tone_voice", "custom", "custom_voice"]) {
    assert.ok(structure.includes(`"${mode}"`), `structure.js offers ${mode}`);
  }
  assert.ok(structure.includes("sound_modes"), "setup saves per-event modes");
  assert.ok(!structure.includes("sound-voice-mode"), "global voice select removed");
  const control = read("static/admin_control.html");
  assert.ok(control.includes("/duplicate"), "tournament copy endpoint wired");
  assert.ok(control.includes("Copy tournament"), "tournament copy button");
  const tournaments = read("static/admin_tournaments.html");
  assert.ok(tournaments.includes("/duplicate"), "tournament list copy wired");
  const profileEdit = read("static/admin_profile_edit.html");
  assert.ok(profileEdit.includes("/duplicate"), "profile copy endpoint wired");
  assert.ok(profileEdit.includes("Copy profile"), "profile copy button");
  const profiles = read("static/admin_profiles.html");
  assert.ok(profiles.includes("/duplicate"), "profile list copy wired");
});
