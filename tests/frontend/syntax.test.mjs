// Syntax-check every script the server ships: the standalone files in
// static/ plus each inline <script> block in the HTML pages. Compiling
// with vm.Script is the node --check equivalent and needs no npm
// dependencies, so CI gains no new supply chain for a lint step.
// Behavioural coverage for the pure helpers lives in app.test.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const staticDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "static");
const files = readdirSync(staticDir).sort();

function compile(code, filename) {
  assert.doesNotThrow(() => new vm.Script(code, { filename }), filename);
}

for (const file of files.filter((f) => f.endsWith(".js"))) {
  test(`static/${file} parses`, () => {
    compile(readFileSync(join(staticDir, file), "utf8"), file);
  });
}

for (const file of files.filter((f) => f.endsWith(".html"))) {
  test(`static/${file} inline scripts parse`, () => {
    const html = readFileSync(join(staticDir, file), "utf8");
    const blocks = [...html.matchAll(/<script(?![^>]*\bsrc=)[^>]*>([\s\S]*?)<\/script>/g)];
    assert.ok(blocks.length > 0, `${file} has an inline script`);
    blocks.forEach((block, i) => compile(block[1], `${file}#script${i + 1}`));
  });
}
