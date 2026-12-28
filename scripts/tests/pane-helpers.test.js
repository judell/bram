// Pane helper tests: one per fixed bug, on the REAL app/__shell/helpers.js.
// Run: node scripts/tests/pane-helpers.test.js
const assert = require("node:assert");
const loadHelpers = require("./helpers-window.js");

const tests = [];
const test = (name, fn) => tests.push({ name, fn });
// Objects from the vm context have another realm's prototypes; compare as JSON.
const same = (a, b) => assert.strictEqual(JSON.stringify(a), JSON.stringify(b));

test("every approval records the gate its turn line shows", () => {
  const w = loadHelpers();
  const items = [{ id: "new" }, { id: "begun", status: "proposed", begunAtMs: 5 }, { id: "done", status: "applied" }];
  const gates = (selectedIds, oneShot) => {
    const r = w.__bramPrepareBatchWorklistActionSubmission({ items, selectedIds, oneShot, kind: "approved" });
    const sent = JSON.parse(r.turnText.replace("approved: ", "")).items;
    same(r.authorizationPayload.items, sent);
    return r.authorizationPayload.items.map((i) => i.gate);
  };
  same(gates(["new", "begun"]), ["to apply", "to apply"]);
  same(gates(["new", "done"], false), ["to apply", "to commit"]);
  same(gates(["new"], true), ["apply-and-commit"]);
});

(async () => {
  let failed = 0;
  for (const t of tests) {
    try {
      await t.fn();
      console.log("ok   " + t.name);
    } catch (e) {
      failed++;
      console.log("FAIL " + t.name + "\n" + (e && e.stack));
    }
  }
  console.log(failed ? failed + " failed" : "all " + tests.length + " passed");
  process.exit(failed ? 1 : 0);
})();
