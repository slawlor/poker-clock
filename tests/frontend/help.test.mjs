// Unit tests for the pure helpers in static/help.js (built-in
// manual search/highlighting), loaded in a vm with no DOM: the
// wiring IIFE must no-op without a search input.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const helpJs = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "static", "help.js");
const sandbox = { console };
sandbox.window = sandbox;
vm.createContext(sandbox);
vm.runInContext(readFileSync(helpJs, "utf8"), sandbox, { filename: "help.js" });

const { helpQueryTerms, highlightTerms } = sandbox;

test("helpQueryTerms tokenizes like the server", () => {
  assert.deepEqual([...helpQueryTerms("Colour-Up!")], ["colour", "up"]);
  assert.deepEqual([...helpQueryTerms("  admin PIN  ")], ["admin", "pin"]);
  assert.deepEqual([...helpQueryTerms("")], []);
  assert.deepEqual([...helpQueryTerms(null)], []);
});

// Minimal DOM stub: text/element/fragment nodes with childNodes,
// parentNode.replaceChild, appendChild and textContent.
function textNode(value) {
  return { nodeType: 3, nodeValue: value, parentNode: null };
}
function element(tag) {
  return {
    nodeType: 1,
    tagName: tag.toUpperCase(),
    childNodes: [],
    parentNode: null,
    textContent: "",
    appendChild(child) {
      child.parentNode = this;
      this.childNodes.push(child);
      return child;
    },
    replaceChild(next, old) {
      const i = this.childNodes.indexOf(old);
      const incoming = next.nodeType === 11 ? next.childNodes : [next];
      for (const n of incoming) n.parentNode = this;
      this.childNodes.splice(i, 1, ...incoming);
      return old;
    },
  };
}
const doc = {
  createElement: element,
  createTextNode: textNode,
  createDocumentFragment: () => ({ ...element("#fragment"), nodeType: 11 }),
};

function render(node) {
  if (node.nodeType === 3) return node.nodeValue;
  const inner = node.childNodes.map(render).join("") || node.textContent;
  return node.tagName === "MARK" ? `<mark>${inner}</mark>` : inner;
}

test("highlightTerms wraps matches and keeps surrounding text", () => {
  const root = element("article");
  root.appendChild(textNode("Interest accrues; interest again."));
  const count = highlightTerms(root, ["interest"], doc);
  assert.equal(count, 2);
  assert.equal(render(root), "<mark>Interest</mark> accrues; <mark>interest</mark> again.");
});

test("highlightTerms prefers the longest term and skips scripts", () => {
  const root = element("article");
  root.appendChild(textNode("colour-up time"));
  const script = element("script");
  script.appendChild(textNode("colour"));
  root.appendChild(script);
  const count = highlightTerms(root, ["colour", "colour-up"], doc);
  // "colour-up" is one term only if tokenized that way; with both
  // terms present the longer wins at the same position. The script
  // text is not highlighted.
  assert.equal(count, 1);
  assert.equal(render(root), "<mark>colour-up</mark> timecolour");
  assert.equal(highlightTerms(root, [], doc), 0);
  assert.equal(highlightTerms(null, ["x"], doc), 0);
});
