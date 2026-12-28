// Selection prediction in the gate bar (issue-425-retire-replay, Codex review).
// Run: node scripts/tests/selection-prediction.test.js
// Loads the REAL app/__shell/helpers.js under the stub window of
// helpers-window.js and checks the two pane rules the review asked for:
//   1. the request key changes when membership turns fresh under an unchanged
//      state key, so "not ready" can't stay hidden after it becomes ready;
//   2. an answer renders only when fresh, for this selection, and computed
//      under the board's current state key.
const assert = require("node:assert");
const real = require("./helpers-window.js")();

const key = real.__bramSelectionPredictionKey;
const line = real.__bramSelectionTakeLine;
const sel = ["top", "bottom"];
const board = (k, stale) => ({ membershipStateKey: k, membershipStale: stale, items: [] });
const answer = (over) =>
  Object.assign(
    {
      ready: true, stale: false, mode: "whole-file", added: 3, removed: 3,
      unowned: [{ path: "f.txt", added: 1, removed: 1 }],
      ids: ["top", "bottom"], stateKey: "K",
    },
    over || {},
  );

// 1. Readiness changes the request even when the state key doesn't.
assert.notStrictEqual(key(board("K", true), sel), key(board("K", false), sel));
assert.strictEqual(key(board("", false), sel), "", "no key until membership has one");
assert.strictEqual(key(board("K", false), ["top"]), "", "one item: the row says it");

// 2. Only a fresh answer, for this selection, under the board's key.
// An ordinary whole-file answer says nothing here (plain words, 910a574e):
// lines no item wrote are disclosed by the (i) next to Commit instead.
assert.strictEqual(line(answer(), sel, board("K", false)), "", "ordinary answer is silent");
// One started item outside the selection also changing a file: the gate
// would refuse (#504), so the line names it and the way out.
const held = answer({ ready: false, entangledWith: ["other"] });
const ok = line(held, sel, board("K", false));
assert.match(ok, /other is also changing these files/);
assert.match(ok, /Tick other too to commit them together/);
assert.strictEqual(line(held, ["bottom", "top"], board("K", false)), ok, "order-insensitive");
assert.match(
  line(answer({ ready: false, entangledWith: ["a", "b"] }), sel, board("K", false)),
  /a and b are also changing/,
);
assert.strictEqual(line(answer({ stale: true, entangledWith: ["other"] }), sel, board("K", false)), "", "stale answer");
assert.strictEqual(line(answer({ stateKey: "K-old", entangledWith: ["other"] }), sel, board("K", false)), "", "other state");
assert.strictEqual(line(answer({ ids: ["top", "other"], entangledWith: ["x"] }), sel, board("K", false)), "", "other selection");
assert.strictEqual(line(held, sel, board("", false)), "", "board has no key");

console.log("selection-prediction: all assertions passed");
