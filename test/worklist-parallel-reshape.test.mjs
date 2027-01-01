import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = path => readFileSync(new URL("../app/" + path, import.meta.url), "utf8");
const helpers = source("__shell/helpers.js");

// The real helpers, with the send and the composer stubbed.
const sent = [];
const traced = [];
const stored = new Map();
const window = {
  parent: { __bramProjectKey: "/proj" },
  sessionStorage: {
    getItem: k => (stored.has(k) ? stored.get(k) : null),
    setItem: (k, v) => stored.set(k, String(v)),
  },
  __bramPlanTrace: (board, steps, op) => traced.push(op),
  __bramIframeTrace: (kind, rec) => traced.push(kind + ":" + rec.op),
  __bramW2SetSelection: ids => { window.selected = ids; },
  __bramInflightBlocker: () => "",
  __bramDelegatedBindings: claim => (claim && claim.delegated) || [],
  __bramDelegatedBlocker: (claim, sel) =>
    ((claim && claim.delegated) || []).some(b => b.ids.some(id => sel.includes(id))) ? "held" : "",
  __bramItemInflightKind: () => "",
  __bramBoxWords: () => "",
  __bramWithBoxWords: text => text,
  __bramWorklist2BatchIterate: (ids, text) => sent.push({ ids, text }),
  __bramSelectionTakeLine: () => "",
  __bramStartConsequence: () => "",
};
const context = { window, __bramPlanSteps: board => (board && board.plan && board.plan.steps) || [] };
const body = name => {
  const start = helpers.indexOf(name);
  assert.ok(start >= 0, name);
  return helpers.slice(start, helpers.indexOf("\n}", start) + 3);
};
for (const name of [
  "DeclaredFiles", "DeclaredCovers", "ItemStarted", "BoundIds", "SharedFilesBlock", "SharedFilesBlocker", "Worklist2Begun",
  "PlanVisible", "ShowSequenceButton", "NextMoveSlot", "ReshapeShares", "ReshapeOffer", "ReshapeShown",
  "GateBlockLineShown", "ReshapeWhy", "ReshapeFeedback", "ReshapeSend", "ReshapeDismiss",
  "ProjectScopedKey", "ReshapeMemo", "ReshapeRemember", "PlanAdded", "PlanAddedLine", "PlanAddedLabel",
  "TickPlanAdded", "ToggleRowSelection", "ShowStartConsequence",
]) {
  vm.runInNewContext(body("window.__bram" + name + " = function"), context);
}
vm.runInNewContext(body("function __bramReshapeShareList") + "; this.__bramReshapeShareList = __bramReshapeShareList;", context);

const item = (id, files, extra = {}) => ({ id, status: "proposed", files, ...extra });
const limits = item("limits", ["src/limits.rs", "app/helpers.js"]);
const context2 = item("context", ["app/Context.xmlui", "app/helpers.js"]);
const docs = item("docs", ["docs/a.md"]);
const board = (items, plan) => ({ items, plan });
// Through JSON: the helpers run in another context, whose arrays are not this one's.
const plain = v => JSON.parse(JSON.stringify(v));
const offer = (b, sel, claim, memo = null) => plain(window.__bramReshapeOffer(b, sel, claim || {}, memo));

test("two unstarted proposals sharing a file get the offer, naming the file and both items", () => {
  const o = offer(board([limits, context2]), ["limits", "context"]);
  assert.deepEqual(o.shares, [{ path: "app/helpers.js", ids: ["limits", "context"] }]);
  const why = window.__bramReshapeWhy(board([limits, context2]), ["limits", "context"], {});
  assert.match(why.body, /`app\/helpers\.js`: limits, context/);
  // The offer replaces the shared-files line and the next-move button.
  const b = board([limits, context2]);
  assert.equal(window.__bramGateBlockLineShown(b, ["limits", "context"], {}, ""), false);
  assert.equal(window.__bramNextMoveSlot(b, ["limits", "context"], {}, null, ""), "");
});

test("a disjoint selection, or one item, gets no offer", () => {
  assert.equal(offer(board([limits, docs]), ["limits", "docs"]), null);
  // An unticked item sharing a file with a ticked one makes no offer.
  assert.equal(offer(board([limits, context2, docs]), ["limits", "docs"]), null);
  assert.equal(offer(board([limits, context2]), ["limits"]), null);
  assert.equal(window.__bramNextMoveSlot(board([limits, docs]), ["limits", "docs"], {}, null, ""), "own");
});

test("an independent item beside a sharing pair is sent too, and named in no share", () => {
  const o = offer(board([limits, context2, docs]), ["limits", "context", "docs"]);
  assert.deepEqual(o.ids, ["limits", "context", "docs"]);
  assert.deepEqual(o.shares.map(s => s.ids), [["limits", "context"]]);
});

test("a directory covers the files under it", () => {
  const dir = item("dir", ["app/"]);
  assert.deepEqual(offer(board([dir, limits]), ["dir", "limits"]).shares[0].path, "app/helpers.js");
});

test("a plan that answers the selection wins; a plan for other items does not", () => {
  const current = { steps: [{ verb: "start", ids: ["limits"] }, { verb: "start", ids: ["context"], after: ["limits"] }] };
  assert.equal(offer(board([limits, context2], current), ["limits", "context"]), null);
  const stale = { steps: [{ verb: "start", ids: ["docs", "limits"] }] };
  assert.ok(offer(board([limits, context2, docs], stale), ["limits", "context"]));
});

test("started, applied or held items keep the gate's own line", () => {
  const sel = ["limits", "context"];
  const begun = board([{ ...limits, begunAtMs: 5 }, context2]);
  assert.equal(offer(begun, sel), null);
  assert.equal(window.__bramGateBlockLineShown(begun, sel, {}, ""), true);
  assert.equal(offer(board([{ ...limits, status: "applied" }, context2]), sel), null);
  // An unticked started item holds the shared file.
  const other = item("other", ["app/helpers.js"], { begunAtMs: 5 });
  assert.equal(offer(board([limits, context2, other]), sel), null);
  // A subagent is bound to a ticked item.
  assert.equal(offer(board([limits, context2]), sel, { delegated: [{ ids: ["limits"] }] }), null);
});

test("the click sends one feedback message to the ticked items and starts nothing", () => {
  sent.length = 0;
  const b = board([limits, context2]);
  const sel = ["limits", "context"];
  const memo = window.__bramReshapeSend(b, sel, {}, null);
  assert.equal(sent.length, 1);
  assert.deepEqual(sent[0].ids, sel);
  assert.match(sent[0].text, /`app\/helpers\.js`: limits, context/);
  assert.match(sent[0].text, /Don't start anything/);
  // Sent or dismissed, the offer steps aside and the shared-files line returns.
  assert.equal(offer(b, sel, {}, memo), null);
  assert.equal(window.__bramReshapeDismiss(b, sel, {}, null).key, memo.key);
  assert.equal(window.__bramGateBlockLineShown(b, sel, {}, memo), true);
});

test("the next recommendation reflects the revised files", () => {
  const b = board([limits, context2]);
  const memo = { key: offer(b, ["limits", "context"]).key, sentIds: [] };
  // Reshaped apart: no offer, and Start is no longer blocked.
  const apart = board([limits, item("context", ["app/Context.xmlui", "app/context-detail.js"])]);
  assert.equal(offer(apart, ["limits", "context"], {}, memo), null);
  assert.equal(window.__bramSharedFilesBlocker({}, ["limits", "context"], apart.items), "");
  // A different overlap is a new offer, whatever was dismissed.
  const moved = board([item("limits", ["src/limits.rs", "app/shared.js"]), item("context", ["app/shared.js"])]);
  assert.equal(offer(moved, ["limits", "context"], {}, memo).shares[0].path, "app/shared.js");
});

// plan-not-hidden-by-restructure-offer, the 2027-01-01 case: nine ticked items,
// restructured into ten; the plan names seven, one of them the tenth.
const nine = ["a", "b", "c", "d", "e", "f", "g", "h", "i"].map(id => item(id, [id + ".js"]));
const reshaped = () => {
  const items = nine.map(it => ("ghi".includes(it.id) ? item(it.id, ["app/helpers.js"]) : it)).concat(item("tenth", ["tenth.js"]));
  return board(items, { steps: [{ verb: "start", ids: ["a", "b", "c", "d", "e", "f", "tenth"] }] });
};
const nineIds = nine.map(it => it.id);
const sendForNine = () => {
  stored.clear();
  const before = board(nine.map(it => item(it.id, ["app/helpers.js"])));
  return window.__bramReshapeSend(before, nineIds, {}, window.__bramReshapeMemo());
};
const added = (b, sel, memo) => plain(window.__bramPlanAdded(b, sel, {}, memo));

test("a plan naming an item added after the request says so, and offers no restructure", () => {
  const memo = sendForNine();
  const b = reshaped();
  traced.length = 0;
  assert.deepEqual(added(b, nineIds, memo), ["tenth"]);
  assert.ok(traced.includes("offer-tick"));
  assert.equal(window.__bramPlanAddedLine(b, nineIds, {}, memo), "The plan also needs `tenth`");
  assert.equal(window.__bramPlanAddedLabel(b, nineIds, {}, memo), "Tick it");
  // Three of the nine still share a file: without the line this is a new offer.
  assert.ok(offer(b, nineIds));
  assert.equal(offer(b, nineIds, {}, memo), null);
  assert.equal(window.__bramNextMoveSlot(b, nineIds, {}, null, memo), "");
  assert.equal(window.__bramGateBlockLineShown(b, nineIds, {}, memo), false);
  assert.equal(window.__bramShowStartConsequence(b, nineIds, {}, null, memo), false);
});

test("Tick it ticks the added item, as a row tick does, and the plan shows", () => {
  const memo = sendForNine();
  const b = reshaped();
  traced.length = 0;
  window.selected = null;
  assert.equal(window.__bramPlanVisible(b, nineIds), false);
  assert.equal(window.selected, null, "nothing is ticked without the click");
  window.__bramTickPlanAdded(b, nineIds, {}, memo);
  assert.deepEqual(plain(window.selected), nineIds.concat("tenth"));
  assert.ok(traced.includes("w2-selection:tick"));
  assert.equal(window.__bramPlanVisible(b, window.selected), true);
  assert.deepEqual(added(b, window.selected, memo), []);
});

test("unticking a plan item that was in the request shows neither the plan nor the line", () => {
  const memo = sendForNine();
  const b = reshaped();
  const sel = nineIds.filter(id => id !== "a").concat("tenth");
  assert.equal(window.__bramPlanVisible(b, sel), false);
  assert.deepEqual(added(b, sel, memo), []);
  // Also with the tenth still unticked.
  assert.deepEqual(added(b, nineIds.filter(id => id !== "a"), memo), []);
});

test("the line needs an unstarted item on the board and two plan items ticked", () => {
  const memo = sendForNine();
  const b = reshaped();
  assert.deepEqual(added(b, ["a", "h"], memo), []);
  assert.deepEqual(added(board(b.items.filter(it => it.id !== "tenth"), b.plan), nineIds, memo), []);
  const begun = b.items.map(it => (it.id === "tenth" ? { ...it, begunAtMs: 5 } : it));
  assert.deepEqual(added(board(begun, b.plan), nineIds, memo), []);
  assert.deepEqual(added(board(b.items), nineIds, memo), []);
});

test("an old request says nothing about a later plan for other items", () => {
  const memo = sendForNine();
  const later = ["x", "y", "z"].map(id => item(id, [id + ".js"]));
  const b = board(nine.concat(later), { steps: [{ verb: "start", ids: ["x", "y", "z"] }] });
  // z was unticked by hand: the plan steps aside, with no nudge to tick it.
  assert.deepEqual(added(b, ["x", "y"], memo), []);
});

test("a sent offer stays away after a reload; a changed selection with new shares brings a new one", () => {
  stored.clear();
  const b = board([limits, context2, docs, item("more", ["docs/a.md"])]);
  const sel = ["limits", "context"];
  window.__bramReshapeSend(b, sel, {}, window.__bramReshapeMemo());
  const reloaded = window.__bramReshapeMemo();
  assert.equal(offer(b, sel, {}, reloaded), null);
  assert.ok(offer(b, ["limits", "context", "docs", "more"], {}, reloaded));
});

test("a merely dismissed offer stays away after a reload and never produces the line", () => {
  stored.clear();
  const before = board(nine.map(it => item(it.id, ["app/helpers.js"])));
  window.__bramReshapeDismiss(before, nineIds, {}, window.__bramReshapeMemo());
  const reloaded = window.__bramReshapeMemo();
  assert.equal(offer(before, nineIds, {}, reloaded), null);
  assert.deepEqual(added(reshaped(), nineIds, reloaded), []);
});

test("with no project known, nothing is read or written", () => {
  stored.clear();
  window.parent.__bramProjectKey = "";
  window.__bramReshapeRemember("k", ["a"]);
  assert.equal(stored.size, 0);
  assert.equal(window.__bramReshapeMemo().key, "");
  window.parent.__bramProjectKey = "/proj";
});

test("the gate bar binds the offer row to these helpers", () => {
  const bar = source("tools/components/WorklistGateBar.xmlui");
  for (const call of ["__bramReshapeShown(", "__bramReshapeSend(", "__bramReshapeWhy(", "__bramReshapeDismiss(", "__bramGateBlockLineShown(",
    "__bramPlanAdded(", "__bramPlanAddedLine(", "__bramPlanAddedLabel(", "__bramTickPlanAdded("]) {
    assert.ok(bar.includes("window." + call), call);
  }
  assert.ok(bar.includes('var.gateReshapeDismissed="{window.__bramReshapeMemo()}"'));
  assert.ok(bar.includes('label="Ask to restructure"'));
});
