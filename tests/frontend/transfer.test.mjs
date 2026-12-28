import { test } from "node:test";
import assert from "node:assert/strict";
import { script } from "./assets.mjs";
import vm from "node:vm";

test("import preview distinguishes policy consent from historical payout confirmation", async () => {
  const elements = {};
  const el = id => elements[id] ??= {replaceChildren() {}};
  el("scope").value = "players";
  el("scope").options = [];
  el("file").files = [{name:"archive.json", text:async () => "{}"}];
  const counts = {added:0, matched:0, skipped:0};
  const report = {
    players:counts, profiles:counts, seasons:counts, tournaments:counts,
    sounds:counts, credit_transactions:counts, cash_sessions:counts,
    cash_seats:counts, cash_entries:counts, settlements:counts,
    event_credit_adjustments:counts,
    skipped:[], notes:[], conflicts:[],
    credit_links:0, credit_warnings:[], legacy_bounties:[],
    event_credit_changes:[], event_credit_warnings:[],
    event_credit_requires_confirmation:false, event_credit_held:false,
    event_credit_digest:null,
    credit_changes:[{field:"credit_limit_mode", before:"block", after:"warn"}]
  };
  let query;
  const context = {
    document:{getElementById:el}, URLSearchParams, nav:()=>"", esc:String, money:String,
    api:async url => {query = new URL(url,"http://localhost").searchParams; return report;},
    showError:(_,error)=>{throw error;},
    loadFeatures:async () => ({tournaments:true, seasons:true})
  };
  vm.runInNewContext(script("pages/admin_data"), context);
  await el("inspect").onclick();
  assert.match(el("preview").innerHTML,/block.*warn/);
  assert.equal(el("apply").hidden, true);
  el("replace-credit").checked = true;
  el("replace-credit").onchange();
  assert.equal(el("apply").hidden, false);
  await el("apply").onclick();
  assert.equal(query.get("replace_credit_settings"),"true");

  report.credit_transactions = {added:1,matched:0,skipped:0};
  report.legacy_bounties = [{name:"Old game",unawarded_cents:2500}];
  await el("inspect").onclick();
  assert.equal(el("replace-credit").checked,false);
  assert.equal(el("apply").hidden,true);
  assert.doesNotMatch(el("preview").innerHTML,/Nothing new/);
  el("preserve-legacy").checked=true;
  el("preserve-legacy").onchange();
  assert.equal(el("apply").hidden,false);
  await el("apply").onclick();
  assert.equal(query.get("preserve_legacy_bounties"),"true");
  assert.equal(query.get("replace_credit_settings"),"false");
});

test("service worker only removes outdated Poker Clock caches", async () => {
  const removed = [];
  let activate, done;
  vm.runInNewContext(script("sw"), {
    self:{addEventListener(name,fn){if(name==="activate") activate=fn;},clients:{claim(){}}},
    caches:{keys:async()=>["another-app","poker-clock-shell-v1","poker-clock-shell-v2","poker-clock-shell-v3","poker-clock-shell-v4","poker-clock-shell-v5","poker-clock-shell-v6","poker-clock-shell-v7","poker-clock-shell-v8"],
            delete:name=>removed.push(name)}
  });
  activate({waitUntil(promise){done=promise;}});
  await done;
  assert.deepEqual(removed,["poker-clock-shell-v1","poker-clock-shell-v2","poker-clock-shell-v3","poker-clock-shell-v4","poker-clock-shell-v5","poker-clock-shell-v6","poker-clock-shell-v7"]);
});

test("offline shell cache misses resolve to a network error response", async () => {
  let onFetch;
  const self = {
    location: { origin: "https://clock.test" },
    addEventListener(name, fn) { if (name === "fetch") onFetch = fn; },
  };
  vm.runInNewContext(script("sw"), {
    self, URL, Response,
    caches: { open: async () => ({ match: async () => undefined }) },
    fetch: async () => { throw Error("offline"); },
  });
  let result;
  onFetch({
    request: { url: self.location.origin + "/static/app.js", method: "GET", mode: "cors" },
    respondWith(promise) { result = promise; },
  });
  assert.equal((await result).type, "error");
});

test("event credit preview shows amounts, gates apply on confirmation, copy re-previews", async () => {
  const elements = {};
  const el = id => elements[id] ??= {replaceChildren() {}};
  el("scope").value = "players";
  el("scope").options = [];
  el("file").files = [{name:"archive.json", text:async () => "{}"}];
  const counts = {added:1, matched:0, skipped:0};
  const empty = {added:0, matched:0, skipped:0};
  const report = {
    players:counts, profiles:empty, seasons:empty, tournaments:empty,
    sounds:empty, credit_transactions:empty, cash_sessions:empty,
    cash_seats:empty, cash_entries:empty, settlements:empty,
    event_credit_adjustments:counts,
    skipped:[], notes:[], conflicts:["Weekly"],
    credit_links:0, credit_warnings:[], legacy_bounties:[],
    event_credit_changes:[{player:"Solo", before_cents:0, accrual_added_cents:1000,
      pending_added_cents:0, positive_adjustments_cents:5000,
      negative_adjustments_cents:-700, excluded_accrual_cents:0,
      held_accrual_cents:0, delta_cents:5300, after_cents:5300,
      adjustments_matched:0}],
    event_credit_warnings:["This file adds positive event credit adjustments."],
    event_credit_requires_confirmation:true, event_credit_held:false,
    event_credit_digest:"digest-123",
    credit_changes:[]
  };
  const queries = [];
  const context = {
    document:{getElementById:el}, URLSearchParams, nav:()=>"", esc:String, money:String,
    api:async url => {queries.push(new URL(url,"http://localhost").searchParams); return report;},
    showError:(_,error)=>{throw error;},
    loadFeatures:async () => ({tournaments:true, seasons:true})
  };
  vm.runInNewContext(script("pages/admin_data"), context);
  await el("inspect").onclick();
  assert.match(el("preview").innerHTML,/Event credit/);
  assert.match(el("preview").innerHTML,/Solo/);
  assert.match(el("preview").innerHTML,/5000/);
  assert.match(el("preview").innerHTML,/positive event credit/);
  assert.equal(el("event-credit-choice").hidden, false);
  // Apply stays hidden until the confirmation box is ticked.
  assert.equal(el("apply").hidden, true);
  el("confirm-event-credit").checked = true;
  el("confirm-event-credit").onchange();
  assert.equal(el("apply").hidden, false);
  // Toggling copy re-previews with changed_as_copy in the preview.
  el("changed-copy").checked = true;
  await el("changed-copy").onchange();
  const repreview = queries.at(-1);
  assert.equal(repreview.get("apply"), "false");
  assert.equal(repreview.get("changed_as_copy"), "true");
  // Re-preview resets the confirmation; tick again and apply
  // sends the digest from the preview.
  assert.equal(el("apply").hidden, true);
  el("confirm-event-credit").checked = true;
  el("confirm-event-credit").onchange();
  await el("apply").onclick();
  const apply = queries.at(-1);
  assert.equal(apply.get("apply"), "true");
  assert.equal(apply.get("changed_as_copy"), "true");
  assert.equal(apply.get("confirm_event_credit"), "digest-123");
});
