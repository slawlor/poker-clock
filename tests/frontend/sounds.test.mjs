// The 11 custom-sound events are spelled in three places: the
// backend list (src/db.rs SOUND_EVENTS), the setup selects
// (ui/structure.ts) and the clock trigger points
// (ui/pages/clock.ts). Guard against drift between them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { pageSource, read, script } from "./assets.mjs";

const EVENTS = [
  "level_change", "break_start", "break_end", "warning_60",
  "warning_10", "registration_closing", "bubble", "in_the_money",
  "heads_up", "hand_for_hand", "winner",
];

test("backend, setup UI and clock agree on the sound events", () => {
  const db = read("src/db.rs");
  const structure = script("structure");
  const clock = pageSource("clock");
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
  const clock = pageSource("clock");
  assert.ok(clock.includes("preloadCustomSounds()"), "preloads assigned sounds");
  assert.ok(clock.includes('"/api/sounds/"'), "serves from the sound library");
  assert.ok(clock.includes("eventSoundPlan("), "resolves per-event modes");
  assert.ok(!clock.includes("sound_voice_mode"), "legacy global mode is gone");
});

test("setup offers every sound mode and copy buttons exist", () => {
  const structure = script("structure");
  for (const mode of ["off", "tone", "voice", "tone_voice", "custom", "custom_voice"]) {
    assert.ok(structure.includes(`"${mode}"`), `structure.js offers ${mode}`);
  }
  assert.ok(structure.includes("sound_modes"), "setup saves per-event modes");
  assert.ok(!structure.includes("sound-voice-mode"), "global voice select removed");
  const control = pageSource("admin_control");
  assert.ok(control.includes("/duplicate"), "tournament copy endpoint wired");
  assert.ok(control.includes("Copy tournament"), "tournament copy button");
  const tournaments = pageSource("admin_tournaments");
  assert.ok(tournaments.includes("/duplicate"), "tournament list copy wired");
  const profileEdit = pageSource("admin_profile_edit");
  assert.ok(profileEdit.includes("/duplicate"), "profile copy endpoint wired");
  assert.ok(profileEdit.includes("Copy profile"), "profile copy button");
  const profiles = pageSource("admin_profiles");
  assert.ok(profiles.includes("/duplicate"), "profile list copy wired");
});
