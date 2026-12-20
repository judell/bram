import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = path => readFileSync(new URL("../app/" + path, import.meta.url), "utf8");
const helpers = source("__shell/helpers.js");
const window = {};
for (const name of ["CurrentSessionOf", "RosterForSession", "FooterChildKey"]) {
  const start = helpers.indexOf("window.__bram" + name + " = function");
  assert.ok(start >= 0, name);
  vm.runInNewContext(helpers.slice(start, helpers.indexOf("\n};", start) + 3), { window });
}

// Exercise the actual XMLUI listener with the same scalar change detection.
const listener = source("tools/Main.xmlui").match(
  /listenTo="\{(window\.__bramFooterChildKey[^"]+)\}"\s+onDidChange="([^"]+)"/
);
assert.ok(listener);
const js = text => text.replaceAll("&amp;", "&");
const roster = { mainProvider: "antigravity", sessionId: "p", agents: [{ agentId: "a" }, { agentId: "b" }] };
const parent = { provider: "antigravity", id: "p", current: true };

function footer() {
  let last = "", requests = 0;
  return (sessions, agents = roster, activeProvider = "antigravity") => {
    const sessionRoster = window.__bramRosterForSession(agents, sessions, activeProvider);
    const context = { window, sessionRoster, footerAgents: { value: agents },
      enhanceStatus: { value: { activeProvider } }, footerSessions: { refetch: () => requests++ } };
    const newValue = vm.runInNewContext(js(listener[1]), context);
    if (last !== newValue) vm.runInNewContext(js(listener[2]), context)({ newValue });
    last = newValue;
    return [requests, sessionRoster];
  };
}

test("first children refresh an empty list once until the parent arrives", () => {
  const update = footer();
  assert.deepEqual(update([], { ...roster, agents: [] }), [0, null]);
  assert.deepEqual(update([]), [1, null]);
  assert.deepEqual(update([], { ...roster, agents: [...roster.agents].reverse() }), [1, null]);
  assert.deepEqual(update([parent]), [1, roster]);
});

test("matched session needs no extra request", () => {
  assert.deepEqual(footer()([parent]), [0, roster]);
});

test("pending or different parent cannot expose the previous children", () => {
  const update = footer();
  assert.deepEqual(update([{ ...parent, pending: true }]), [1, null]);
  assert.deepEqual(update([{ ...parent, id: "other" }]), [1, null]);
});

test("a provider switch rejects a late roster even with the same session ID", () => {
  const update = footer();
  assert.deepEqual(update([parent]), [0, roster]);
  assert.deepEqual(update([parent], roster, "codex"), [0, null]);
  const next = { ...roster, mainProvider: "codex" };
  assert.deepEqual(update([parent], next, "codex"), [1, null]);
  assert.deepEqual(update([{ ...parent, provider: "codex" }], next, "codex"), [1, next]);
});
