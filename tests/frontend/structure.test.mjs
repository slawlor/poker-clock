// The structure planner UI lives in ui/structure.ts; these checks
// pin the guided flow (plan -> preview -> explicit apply) so a refactor
// cannot silently drop it back to a levels-only generator.
import { test } from "node:test";
import assert from "node:assert/strict";
import { script } from "./assets.mjs";

const structure = script("structure");

test("planner asks players, duration, depth and denomination source", () => {
  for (const id of [
    "gen-entries",
    "plan-extra",
    "plan-hours",
    "gen-minutes",
    "plan-depth",
    "plan-suggest",
    "plan-smallest",
    "plan-count",
    "plan-inventory",
  ]) {
    assert.ok(structure.includes(`id="${id}"`), `structure.js offers ${id}`);
  }
  assert.ok(structure.includes("Plan my structure"));
});

test("planner previews before applying, via the plan endpoint", () => {
  assert.ok(structure.includes('post("/api/structure/plan"'));
  assert.ok(structure.includes("function renderPlan()"));
  assert.ok(structure.includes("function applyPlan()"));
  assert.ok(structure.includes("Apply plan"));
  // Applying validates the edited breakdown against the stack.
  assert.ok(structure.includes("sum !== plan.starting_stack"));
});
