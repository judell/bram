import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const helpers = readFileSync(new URL("../app/__shell/helpers.js", import.meta.url), "utf8");

// The real helpers, with the draft write and the send stubbed.
const written = [];
const sent = [];
let failRef = () => false;
const window = {
  __bramIframeTrace: () => {},
  queueFeedbackDraft: (ref, text) => {
    written.push({ ref, text });
    return Promise.resolve(!failRef(ref));
  },
  submitAuthorizedWorklistTurn: turn => sent.push(turn),
};
const context = { window, Promise, Date };
const body = name => {
  const start = helpers.indexOf(name);
  assert.ok(start >= 0, name);
  return helpers.slice(start, helpers.indexOf("\n}", start) + 3);
};
for (const name of ["FeedbackDraftGroups", "Worklist2BatchIterate"]) {
  vm.runInNewContext(body("window.__bram" + name + " = function"), context);
}
// Through JSON: the helpers run in another context, whose arrays are not this one's.
const plain = v => JSON.parse(JSON.stringify(v));
const groups = (ids, max) => plain(window.__bramFeedbackDraftGroups(ids, 1798788708664, max));
const send = async (ids, text) => {
  written.length = 0;
  sent.length = 0;
  await window.__bramWorklist2BatchIterate(ids, text);
  assert.equal(sent.length, 1, "one turn");
  assert.ok(sent[0].turnText.startsWith("iterate: "));
  return JSON.parse(sent[0].turnText.slice("iterate: ".length)).items;
};

// The selection whose single file name was 265 characters (trace, 2027-01-01T07:31:48Z).
const nine = [
  "issue-516-folder-mode-switch", "tool-step-shows-its-picture", "read-only-subagent-holds-nothing",
  "mouse-move-keeps-the-prompt", "setup-keeps-what-codex-adds", "session-groups-move-retries",
  "git-tab-commit-edge-cases", "approved-reads-cannot-post", "old-state-folder-docs",
];
// What the host does with a ref: feedback_ref_item_ids in lib.rs.
const hostIds = ref => ref.slice(ref.indexOf("-") + 1).split("+").filter(Boolean);

test("the nine items that failed take two short names covering each item once, in order", () => {
  assert.ok(("1798788708664-" + nine.join("+") + ".md").length > 255);
  const g = groups(nine);
  assert.equal(g.length, 2);
  for (const x of g) {
    assert.ok(x.ref.length <= 150, x.ref);
    assert.deepEqual(hostIds(x.ref), x.ids);
  }
  assert.deepEqual(g.flatMap(x => x.ids), nine);
});

test("a short selection is one file, named as before", () => {
  assert.deepEqual(groups(["a", "b"]), [{ ref: "1798788708664-a+b", ids: ["a", "b"] }]);
  assert.deepEqual(groups(["a"]), [{ ref: "1798788708664-a", ids: ["a"] }]);
  assert.deepEqual(groups([]), []);
});

test("an id too long to share gets a name to itself", () => {
  const long = "x".repeat(200);
  const g = groups(["a", long, "b", "c"]);
  assert.deepEqual(g.map(x => x.ids), [["a"], [long], ["b", "c"]]);
});

test("a name that exactly fits is used; one character more starts the next", () => {
  // "1798788708664-" is 14 characters.
  assert.equal(groups(["aaa", "bbb"], 21).length, 1);
  assert.equal(groups(["aaa", "bbb"], 20).length, 2);
});

test("the send writes one draft per name and one turn for every item", async () => {
  failRef = () => false;
  const items = await send(nine, "restructure these");
  assert.equal(written.length, 2);
  assert.ok(written.every(w => w.text === "restructure these"));
  assert.deepEqual(items.map(i => i.id), nine);
  for (const i of items) {
    assert.ok(hostIds(i.feedbackRef).includes(i.id));
    assert.equal(i.feedback, undefined);
  }
  assert.equal(new Set(items.map(i => i.feedbackRef)).size, 2);
});

test("a draft that fails to save sends only its own items inline", async () => {
  const first = groups(nine)[0];
  failRef = ref => hostIds(ref)[0] === first.ids[0];
  const items = await send(nine, "restructure these");
  for (const i of items) {
    if (first.ids.includes(i.id)) assert.deepEqual(i, { id: i.id, feedback: "restructure these" });
    else assert.ok(i.feedbackRef && i.feedback === undefined);
  }
  failRef = () => false;
});

test("two items still send one shared ref", async () => {
  const items = await send(["a", "b"], "hello");
  assert.equal(written.length, 1);
  assert.equal(items[0].feedbackRef, items[1].feedbackRef);
});
