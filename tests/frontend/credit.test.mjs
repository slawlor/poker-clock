import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const html = readFileSync(new URL("../../static/admin_credit.html", import.meta.url), "utf8");
const script = html.split("<script>")[1].split("</script>")[0];

async function openCredit(clipboard, allowCopy) {
  const elements = {};
  const el = id => elements[id] ??= {
    removeAttribute(key) { delete this[key]; },
    focus() {}, select() { this.selected = true; }, scrollIntoView() {}
  };
  const context = {
    document: {
      getElementById: el,
      execCommand(command) {
        assert.equal(command, "copy");
        assert.equal(el("statement-text").selected, true);
        return allowCopy;
      }
    },
    navigator: {clipboard}, nav: () => "", esc: String, showError: (_,e) => {throw e;},
    api: async path => path === "/api/credit"
      ? {accounts:[], settings:{}, totals:{}}
      : {settings:{}, transactions:[], balance_cents:0,
         email: path.includes("/1?") ? "a+1@example.com" : null,
         statement: path.includes("/1?") ? "Ann & Co\n$5 #1" : "Ben"}
  };
  vm.runInNewContext(script, context);
  await context.selectPlayer(1);
  return {el, context};
}

test("LAN HTTP copies synchronously and prepares a mail link for the selected account", async () => {
  const {el, context} = await openCredit(undefined, true);
  await context.copyStatement();
  assert.equal(el("statement-status").textContent, "Statement copied.");
  const mail = el("statement-mail");
  const url = new URL(mail.href);
  assert.equal(decodeURIComponent(url.pathname), "a+1@example.com");
  assert.equal(url.searchParams.get("body"), "Ann & Co\r\n$5 #1");
  await context.selectPlayer(2);
  assert.equal(mail.hidden, true);
  assert.equal(mail.href, undefined);
  assert.equal(el("statement-text").value, "Ben");
});

test("blocked clipboard leaves the statement selected for manual copy", async () => {
  const {el, context} = await openCredit({writeText: async () => {throw Error("denied");}}, false);
  await context.copyStatement();
  assert.equal(el("statement-text").hidden, false);
  assert.equal(el("statement-text").selected, true);
  assert.match(el("statement-status").textContent, /selected text/);
});

test("secure context uses clipboard API immediately", async () => {
  let copied;
  const {context} = await openCredit({writeText: text => {copied = text;}}, false);
  const pending = context.copyStatement();
  assert.equal(copied, "Ann & Co\n$5 #1");
  await pending;
});
