import { test } from "node:test";
import assert from "node:assert/strict";
import { script as loadScript } from "./assets.mjs";
import vm from "node:vm";

const script = loadScript("pages/admin_credit");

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
    URLSearchParams, navigator: {clipboard}, nav: () => "", esc: String, showError: (_,e) => {throw e;},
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

test("settlement void can be cancelled or confirmed with an external payment", async () => {
  const {el, context} = await openCredit(undefined, false);
  const dialog = el("void-dialog");
  const writes = [];
  context.confirm = () => true;
  context.fetch = async () => ({
    status: 409,
    json: async () => ({requires_confirmation:true, settlement:true, warnings:["Both accounts change"]})
  });
  context.post = async (url, body) => writes.push([url, body.confirm, body.keep_paid]);
  dialog.showModal = () => {};
  for (const choice of ["cancel", "void"]) {
    dialog.addEventListener = (event, done) => {
      assert.equal(event, "close");
      assert.equal(el("void-warning").textContent, "Both accounts change");
      assert.equal(el("keep-paid").checked, false);
      el("keep-paid").checked = true;
      dialog.returnValue = choice;
      done();
    };
    await context.voidTxn(42);
  }
  assert.deepEqual(writes, [["/api/credit/players/1/transactions/42/void", true, true]]);
});

test("switching players clears drafts and cancels in-flight statement reads", async () => {
  const {context, el} = await openCredit(undefined, false);
  const fields = ["txn-amount","txn-note","txn-when","import-file"];
  for (const field of fields) el(field).value = "previous player";
  const {promise,resolve} = Promise.withResolvers();
  el("import-file").files = [{text:() => promise}];
  context.post = () => assert.fail("wrong account");
  const importing = context.importStatement();
  await context.selectPlayer(2);
  resolve("Ann's statement");
  await importing;
  for (const field of fields) assert.equal(el(field).value,"");
});

test("failed cash session switch hides previous details and clears the draft", async () => {
  const fields = {};
  const el = id => fields[id] ??= {value:""};
  const pending = () => new Promise(() => {});
  const context = {document:{getElementById:el}, nav:() => "", api:pending,
    location:{search:""}, URLSearchParams, setInterval(){}, loadFeatures:pending, showError(){}};
  vm.runInNewContext(loadScript("pages/admin_cash"),context);
  vm.runInContext("selected=1; detail={id:1};",context);
  el("entry-amount").value = "175";
  context.api = async () => {throw Error("unavailable");};
  await context.selectSession(2);
  assert.equal(el("detail-card").hidden,true);
  assert.equal(el("entry-amount").value,"");
  assert.equal(vm.runInContext("detail",context), null);
  const elapsed = {dataset:{elapsedBase:"120", fetchedAt:"1"}};
  const hourly = {dataset:{seatedBase:"7200",hourlyNet:"-1"}};
  context.performance = {now:() => 3000};
  context.document.querySelectorAll = sel => sel.startsWith("[data-elapsed") ? [elapsed]
    : sel === "[data-hourly-net]" ? [hourly] : [];
  context.cashDurationText = context.hourlyText = String;
  context.tickTimers();
  assert.equal(elapsed.textContent,"122");
  assert.equal(hourly.textContent,"-1");
});
