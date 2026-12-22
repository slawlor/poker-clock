// Check classic-script syntax after TypeScript compilation.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import vm from "node:vm";
import { read } from "./assets.mjs";

const files = readdirSync(new URL("../../ui/dist/", import.meta.url), { recursive: true });
for (const file of files.filter(f => f.endsWith(".js")).sort()) {
  test("ui/dist/" + file + " parses", () => {
    assert.doesNotThrow(() => new vm.Script(read("ui/dist/" + file), { filename: file }));
  });
}
