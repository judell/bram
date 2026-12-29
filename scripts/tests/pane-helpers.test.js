// Pane helper tests: one per fixed bug, on the REAL app/__shell/helpers.js.
// Run: node scripts/tests/pane-helpers.test.js
const assert = require("node:assert");
const loadHelpers = require("./helpers-window.js");
const rates = require("../../app/tools/resources/model-rates.json");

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

test("a dismissal the host couldn't save is said, not shown as done", async () => {
  const dismiss = async (ok) => {
    const seen = [];
    const w = loadHelpers({ globals: { fetch: async () => ({ ok, status: ok ? 200 : 500 }) } });
    w.__bramDismissForgeItem({ refetch: () => seen.push("refetch") }, "a", "m", { error: () => seen.push("toast") });
    await new Promise((r) => setTimeout(r, 20));
    return seen;
  };
  same(await dismiss(true), ["refetch"]);
  same(await dismiss(false), ["toast"]);
});

test("a subagent's header names the state its chip shows", () => {
  const w = loadHelpers();
  const line = (state, waitReason) =>
    w.__bramSubagentHeaderLine({ agentId: "a1", description: "Look", state, waitReason });
  assert.strictEqual(line("running", ""), "Subagent: Look — running…");
  assert.strictEqual(line("finished", ""), "Subagent: Look — finished");
  assert.strictEqual(line("waiting", "background-work"), "Subagent: Look — waiting on its own background work");
  assert.strictEqual(line("waiting", "no-record"), "Subagent: Look — stopped with no completion recorded");
  assert.strictEqual(line("", ""), "Subagent: Look");
});

test("an MCP call reads and renders the same under either spelling", () => {
  const w = loadHelpers();
  assert.strictEqual(w.__bramToolDisplayName("mcp__supabase__execute_sql"), "supabase.execute_sql");
  assert.strictEqual(w.__bramToolDisplayName("supabase.execute_sql"), "supabase.execute_sql");
  assert.strictEqual(w.__bramToolDisplayName("Bash"), "Bash");
  const rows = '[{"id":1,"name":"a"},{"id":2,"name":"b"}]';
  const claude = w.__bramFormatToolResult(rows, "mcp__supabase__execute_sql", "");
  assert.ok(claude.includes("| id"), claude);
  assert.strictEqual(w.__bramFormatToolResult(rows, "supabase.execute_sql", ""), claude);
});

test("an approval with nothing left to name approves nothing", () => {
  const w = loadHelpers();
  const items = [{ id: "started", status: "applied" }, { id: "waiting", status: "applied" }];
  let sent = null;
  w.submitAuthorizedWorklistTurn = (r) => (sent = r);
  // A queued Start, delivered after its item was applied.
  w.__bramGateAct("start", items, ["started"], null, { now: true, delivery: true, text: "" });
  same(sent.authorizationPayload.items, []);
  same(sent.turnText, 'approved: {"items":[]}');
});

// The pane with a host that records what it was asked to write to the terminal.
const withHost = (reply = () => undefined) => {
  const writes = [];
  const invoke = async (cmd, args) => {
    const out = reply(cmd, args);
    if (cmd === "queue_pty_intent") writes.push(args.payload.data);
    return out;
  };
  const globals = { __TAURI__: { core: { invoke } }, __bramSentMenuAnswerIds: new Set() };
  return { w: loadHelpers({ globals }), writes };
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

test("a push that landed refreshes the lists and passes on the host's notice", async () => {
  for (const reply of [null, "Pushed, but your changes are in the stash."]) {
    const { w } = withHost(() => reply);
    const seen = [];
    const ds = (name) => ({ refetch: () => seen.push(name) });
    w.gitPush(ds("commits"), ds("status"), "main", () => seen.push("error"), (n) => seen.push(n));
    await wait(5);
    same(seen, reply ? [reply, "commits", "status"] : ["commits", "status"]);
  }
});

test("a typed answer follows only the digit that opened its input", async () => {
  const marked = [];
  const { w, writes } = withHost((cmd, args) => {
    if (cmd === "queue_pty_intent") marked.push(args.payload.freeText === true);
  });
  w.bramAgentMenu = { promptId: "p1" };
  w.__bramAnswerTypeSomething("3", "blue", "p1");
  w.__bramAnswerTypeSomething("3", "blue", "p1"); // a double click
  await wait(500);
  same(writes, ["3", "blue", "\r"]);
  same(marked, [false, true, true]); // so the host can drop them with the digit
  // Another prompt opened before the text was typed.
  writes.length = 0;
  w.bramAgentMenu = { promptId: "p2" };
  w.__bramAnswerTypeSomething("3", "red", "p2");
  w.bramAgentMenu = { promptId: "p3" };
  await wait(500);
  same(writes, ["3"]);
});

test("a forge link names the site it opens", () => {
  const w = loadHelpers();
  const site = (url) => w.__bramCommitBlockRows({}, url, null)[0].forgeName;
  same(site("https://github.com/o/gitlab-tools/commit/1"), "GitHub");
  same(site("https://gitlab.example.com/o/r/-/commit/1"), "GitLab");
});

test("an image that finishes uploading after a send goes with the next one", async () => {
  let answerUpload;
  const upload = new Promise((r) => (answerUpload = r));
  const w = loadHelpers({
    globals: {
      fetch: () => upload,
      bramPendingPastedImages: [],
      bramStagingPastedImages: 0,
      FileReader: function () {
        this.readAsArrayBuffer = (file) => {
          this.result = file.bytes;
          this.onload();
        };
      },
    },
  });
  const staged = w.bramStagePastedImage({ type: "image/png", bytes: new ArrayBuffer(4) }, "message-agent");
  same(w.bramConsumePastedImagePaths("message-agent"), []); // Enter, upload still out
  answerUpload({ ok: true, json: async () => ({ path: "/paste/1.png" }) });
  await staged;
  same(w.bramConsumePastedImagePaths("message-agent"), ["/paste/1.png"]);
});

test("a refused gate click tells the pane why, and sends no turn", async () => {
  const reason = "a.js is being changed by other. Commit or Drop that item first.";
  const { w, writes } = withHost((cmd) =>
    cmd === "record_worklist_action_authorization" ? Promise.reject(reason) : undefined,
  );
  let seen = null;
  w.bramSubscribeGateRefusal()((v) => (seen = v));
  w.submitAuthorizedWorklistTurn({ turnText: "approved: {}", authorizationPayload: { kind: "approved", items: [{ id: "a" }] } });
  await wait(5);
  const said = [];
  w.__bramToastGateRefusal(seen, { error: (m) => said.push(m) });
  same(said, ["Nothing was sent to the agent. " + reason]);
  same(writes, []);
  // Nothing left to approve: said in the user's terms, without asking the host.
  w.submitAuthorizedWorklistTurn({ turnText: "approved: {}", authorizationPayload: { kind: "approved", items: [] } });
  await wait(5);
  assert.match(seen.message, /click again/);
});

test("a refused Start puts the message box's words back, once", async () => {
  const { w } = withHost((cmd) =>
    cmd === "record_worklist_action_authorization" ? Promise.reject("a.js is being changed by other.") : undefined,
  );
  let seen = null;
  w.bramSubscribeGateRefusal()((v) => (seen = v));
  w.__bramSetMessageAgentText("mind the tests");
  w.__bramGateAct("start", [{ id: "a", status: "proposed", files: ["a.js"] }], ["a"], null);
  same(w.__bramMessageAgentText, ""); // the click empties the box
  await wait(5);
  w.__bramSetMessageAgentText("typed since");
  const put = [];
  const box = { value: "typed since", setValue: (v) => put.push(v) };
  w.__bramRestoreRefusedWords(seen, box);
  w.__bramRestoreRefusedWords(seen, box);
  same(put, ["typed since\n\nmind the tests"]);
});

test("a suggested session keeps the cause it was posted with", () => {
  const w = loadHelpers();
  let seen = null;
  w.__bramSessionSuggestLastAt = 0;
  w.__bramSessionSuggestSubscribers = new Set([(s) => (seen = s)]);
  w.__bramSessionSuggestIngest({ atMs: Date.now(), name: "n", whatsNext: "w", cause: "limit" });
  assert.strictEqual(w.__bramNewSessionCauseDefault(seen.cause), "limit");
});

test("the Files tree and its search show a rename to a name of the same length", () => {
  const w = loadHelpers();
  const rows = (...names) => ({ rows: names.map((n) => ({ id: n, name: n, isDir: false })) });
  const tree = (p) => w.__bramFilesTreeData(p, null).map((r) => r.id);
  same(tree(rows("a.txt", "m1.txt", "z.txt")), ["a.txt", "m1.txt", "z.txt"]);
  same(tree(rows("a.txt", "m2.txt", "z.txt")), ["a.txt", "m2.txt", "z.txt"]);
  const found = (path) =>
    w.__bramFilesSearchTree("word", rows("a.txt"), { total: 1, hits: [{ path, line: 1, text: "word" }] }).nodes.map((n) => n.id);
  same(found("m1.txt"), ["m1.txt", "m1.txt#L1#0"]);
  same(found("m2.txt"), ["m2.txt", "m2.txt#L1#0"]);
});

test("the don't-close warning reads the issue the phrase names, not a count", () => {
  const w = loadHelpers();
  const says = (text, ticked, want) => same(w.__bramCloseContradiction(text, ticked), want);
  says("Fixes 3 bugs; do not close #5", [5], [5]);
  says("#5: 2 tests still fail, don't close", [5], [5]);
  says("#4 is done. #5 isn't, so do not close", [5], [5]);
  says("do not close 5", [5], [5]);
  says("do not close the other one (#6)", [5], []);
  says("do not close it", [5], [5]);
});

test("a pending delete or rename reads the same for every agent", () => {
  const w = loadHelpers();
  for (const provider of ["claude", "codex", "opencode", "antigravity"]) {
    const item = { id: "s1", provider };
    assert.strictEqual(w.__bramSessionEditTooltip(item, "delete", ["s1"], []), "delete pending");
    assert.strictEqual(w.__bramSessionEditTooltip(item, "rename", [], ["s1"]), "rename pending");
  }
});

test("Release asks first while a subagent runs, whoever named the hold", () => {
  const { w } = withHost();
  const asks = (agentId, agents) =>
    w.__bramDelegatedReleaseClick({ delegated: [{ agentId, ids: ["item"] }] }, ["item"], { agents });
  same(asks("child1", [{ agentId: "child1", state: "running" }]), ["child1"]); // Claude, OpenCode
  same(asks("child1", [{ agentId: "other", state: "running" }]), []);
  same(asks("dispatch-1", [{ agentId: "rollout-9", state: "running" }]), ["dispatch-1"]); // Codex, Antigravity
  same(asks("dispatch-1", [{ agentId: "rollout-9", state: "finished" }]), []);
});

test("a stuck subagent offers Stop only where Claude can stop it", () => {
  const w = loadHelpers();
  const why = (agentType) => {
    const deferral = { stalled: true, basis: "age", quietMs: 25 * 60000 };
    const claim = { delegated: [{ agentId: "c", agentType, ids: ["item"], sessionId: "s", deferral }] };
    return w.__bramDelegatedWhy(claim, ["item"], { sessionId: "s", agents: [] });
  };
  assert.match(why("general-purpose"), /Click Stop/);
  assert.match(why("OpenCode"), /for 25 minutes now\. Release if/);
});

test("the transcript's row snapshot is the main list's, not a subagent peek's", () => {
  const w = loadHelpers();
  const said = (text) => ({ turns: [{ role: "user", text }] });
  const main = w.__bramLiveTranscriptEvents(said("main"));
  w.__bramTranscriptEventsFromTurns(said("peek"));
  same(w.__bramLastTranscriptEvents, main);
  w.__bramLiveTranscriptEvents({ turns: [] }); // an empty session
  same(w.__bramLastTranscriptEvents, []);
});

test("the inspector tap keeps following after XMLUI trims its buffer", () => {
  const w = loadHelpers();
  const seen = [];
  w.logToHost = (p) => p.subkind === "inspector-event" && seen.push(p.entry.n);
  const logs = (w._xsLogs = [{ n: 0 }]);
  const add = (...ns) => ns.forEach((n) => logs.push({ n }));
  w.__startInspectorTap();
  add(1, 2, 3, 4);
  w.__inspectorTapTick();
  logs.splice(0, 3); // the trim: oldest entries go, in place
  add(5);
  w.__inspectorTapTick();
  same(seen, [1, 2, 3, 4, 5]);
  logs.length = 0; // the Inspector's Clear
  w.__inspectorTapTick();
  add(6);
  w.__inspectorTapTick();
  w.__inspectorTapTick();
  same(seen, [1, 2, 3, 4, 5, 6]);
});

// XMLUI's module collector takes only var and function statements; a top-level
// const or let is dropped without a word, and reads as undefined.
test("Globals.xs declares nothing the xs engine drops", () => {
  const src = require("node:fs").readFileSync(require("node:path").join(__dirname, "../../app/tools/Globals.xs"), "utf8");
  same(src.match(/^(const|let)\b.*$/gm), null);
});

test("a ticked file that leaves the Git list loses its tick", () => {
  const w = loadHelpers();
  const wt = { entries: [{ path: "a.txt", state: "untracked" }] };
  same(w.__bramGitListedOnly(wt, ["a.txt", "gone.txt"]), ["a.txt"]);
  same(w.__bramGitListedOnly({ entries: [] }, ["gone.txt"]), []);
  same(w.__bramGitListedOnly({ error: "not-a-git-repo" }, ["a.txt"]), ["a.txt"]);
});

test("a session deleted from the search results leaves them", () => {
  const w = loadHelpers();
  const hits = [{ id: "a", provider: "codex", source: "A · x" }, { id: "b", provider: "codex", source: "B · x" }];
  const lists = [[{ id: "a", provider: "codex", title: "A" }, { id: "b", provider: "codex", title: "B" }]];
  same(w.__bramSessionsSearchRows(hits, lists, ["a"]).map((r) => r.id), ["b"]);
  same(w.__bramSessionsSearchRows(hits, [], ["a"]).map((r) => r.title), ["B"]); // the list already dropped it
});

test("a dated price applies to calls made on or after its day, and only those", () => {
  const w = loadHelpers();
  const label = "Gemini 4 Argon (Medium)";
  const nov = Date.UTC(2026, 10, 30, 23, 59), dec = Date.UTC(2026, 11, 1);
  same(w.__bramModelRatesRow(rates, label, nov).cacheRead, 0.1);
  same(w.__bramModelRatesRow(rates, label, dec).cacheRead, 0.2);
  same(w.__bramModelRatesRow(rates, "gemini-3.8-flash", dec).output, 3.75);
  const s = (id, ms) => ({ provider: "antigravity", id, calls: 1, output: 1e6, models: [label], firstMs: ms, lastMs: ms });
  same(w.__bramCostSessionFolds({ sessions: [s("a", nov), s("b", dec)] }, rates).map((f) => f.usd), [10, 20]);
  const ctx = { tokens: 10.1e6, floor: 0.1e6, calls: 2, model: label, lastCallAtMs: dec };
  same(/\$2\.00 at list prices/.test(w.__bramSessionContextLead("context", ctx, rates)), true);
});

test("the dialog's cache writes are one-hour for Claude Code only", () => {
  const w = loadHelpers();
  const at = (provider) => {
    const ctx = { session: provider + ":s", tokens: 300000, floor: 50000, calls: 3, model: "claude-opus-5" };
    return [w.__bramContextSavingRows(ctx, rates).pop().usd,
      /\$([\d.]+)\*\* the first time/.exec(w.__bramSessionContextLead("context", ctx, rates))[1]];
  };
  same(at("claude"), ["$0.50", "2.50"]);
  same(at("opencode"), ["$0.31", "1.56"]);
});

test("a Claude id ending in a date is priced as the model, and no other name is", () => {
  const w = loadHelpers();
  const row = (model) => w.__bramModelRatesRow(rates, model, 0);
  same(row("claude-haiku-4-5-20251001"), rates.models["claude-haiku-4-5"]);
  same(row("claude-nothing-9-20251001"), null);
  same(row("gpt-5.5-20260101"), null);
  same(row("gemini-3.8-flash-20260101"), null);
});

test("Antigravity's recorded Gemini 3.8 names have a price", () => {
  const w = loadHelpers();
  for (const name of ["Gemini 3.8 Flash (High)", "gemini-3.8-flash-high"])
    same(w.__bramModelRatesRow(rates, name, 0), rates.models["gemini-3.8-flash"]);
});

test("the Cost headline's verb agrees with the sessions it leaves out", () => {
  const w = loadHelpers();
  const s = (id) => ({ provider: "codex", id, calls: 1, models: ["unlisted"], firstMs: 1, lastMs: 1 });
  const head = (...ids) => w.__bramCostHeadline({ sessions: ids.map(s) }, rates, "7d");
  same(head("a").includes("(1 session has no listed price and is left out)"), true);
  same(head("a", "b").includes("(2 sessions have no listed price and are left out)"), true);
});

test("the Cost table's When is the user's day", () => {
  const w = loadHelpers();
  const evening = new Date(2026, 11, 27, 23, 30).getTime();
  const morning = new Date(2026, 11, 27, 0, 30).getTime();
  const row = (id, ms) => ({ provider: "claude", id, thread: "main", calls: 1, models: [], firstMs: ms, lastMs: ms });
  const rows = w.__bramCostSessionRows({ sessions: [row("a", evening), row("b", morning)] }, [], rates, {}, true);
  same(rows.map((r) => r.when), ["2026-12-27", "2026-12-27"]);
});

test("the Cost table titles every provider's sessions", () => {
  const w = loadHelpers();
  const report = { sessions: ["claude", "codex"].map((provider) => ({ provider, id: "s-" + provider, thread: "main", calls: 1, models: [] })) };
  const lists = [[{ provider: "claude", id: "s-claude", title: "One" }], [{ provider: "codex", id: "s-codex", title: "Two" }], undefined, null];
  same(w.__bramCostSessionRows(report, lists, rates, {}, true).map((r) => r.title), ["One", "Two"]);
});

test("the Cost period starts afresh when the page is reopened", () => {
  let now = Date.UTC(2026, 11, 1);
  class Clock extends Date {
    constructor(...a) { super(...(a.length ? a : [now])); }
    static now() { return now; }
  }
  const w = loadHelpers({ globals: { Date: Clock } });
  const first = w.__bramCostSince("7d", 1);
  now += 3 * 86400000;
  same(w.__bramCostSince("7d", 1), first); // one URL while the page is open
  same(w.__bramCostSince("7d", 2), "2026-11-27T00:00:00.000Z");
});

test("Claude's cache writes: one-hour in the main thread, five-minute in subagents", () => {
  const w = loadHelpers();
  const s = (provider, thread) => ({ provider, id: "s", thread, calls: 1, cacheCreation: 1e6, models: ["claude-opus-5"], firstMs: 1, lastMs: 1 });
  const usd = (...sessions) => w.__bramCostSessionFolds({ sessions }, rates)[0].usd;
  same(usd(s("claude", "main")), 10);
  same(usd(s("claude", "main"), s("claude", "subagent")), 16.25);
  same(usd(s("opencode", "main")), 6.25);
});

test("a long prompt is priced at its tier, and a fresh call at its own", () => {
  const w = loadHelpers();
  const m = "claude-haiku-5-5";
  same(w.__bramModelRatesRow(rates, m, 0, 100000).cacheRead, 0.01);
  same(w.__bramModelRatesRow(rates, m, 0, 100001).cacheRead, 0.05);
  // 600k at 0.05 less 50k at 0.01 = 0.0295; cold write 600k at 1 less 50k at 0.2 = 0.59
  const lead = w.__bramSessionContextLead("context", { session: "claude:s", tokens: 600000, floor: 50000, calls: 3, model: m }, rates);
  same([/\$0\.03 at list/.test(lead), /\$0\.59\*\*/.test(lead)], [true, true]);
  const saving = w.__bramContextSavingRows({ session: "claude:s", tokens: 600000, floor: 50000, model: m, pace: { callsPerTurn: 100 } }, rates);
  same(saving.map((r) => r.usd), ["$0.03", "$2.95", "$0.01"]);
  // A model with one price reads as it did.
  same(w.__bramContextSavingRows({ session: "claude:s", tokens: 300000, floor: 50000, model: "claude-opus-5" }, rates).map((r) => [r.usd, r.note]),
    [["$0.13", ""], ["$0.50", "repaid in 4 calls"]]);
  // A provider that charges no cache write still charges for the floor.
  same(w.__bramContextSavingRows({ tokens: 300000, floor: 50000, model: "gpt-6.2-astra" }, rates).map((r) => [r.usd, r.note]),
    [["$0.10", ""], ["$0.40", "repaid in 4 calls"]]);
});

test("a Codex MCP tool's rows are a table, like Claude's", () => {
  const w = loadHelpers();
  const rows = JSON.stringify([{ id: 1, name: "a" }, { id: 2, name: "b" }]);
  const table = w.__bramFormatToolResult(rows, "mcp__db__query");
  same(/\| *id *\|/.test(table), true);
  same(w.__bramFormatToolResult("Script completed\nWall time 1 seconds\nOutput:\n" + rows, "db.query"), table);
  same(w.__bramFormatToolResult(rows, "exec") === table, false);
});

test("Status shows the move's dry run only while state is still in resources/", () => {
  const w = loadHelpers();
  const dry = (p) => w.__bramStateDirPlanMoved(p, "dryRun");
  same(dry({ stateDir: "resources", migrated: null }), true);
  same(dry({ stateDir: ".bram", migrated: null }), false);
  same(dry({ stateDir: ".bram", migrated: { from: "resources", at: "2026-11-04T00:00:00Z" } }), false);
});

test("dismissing the Setup banner lets Show my app through, and only that", () => {
  const w = loadHelpers();
  const status = {
    mode: "workflow", activeProvider: "opencode", startupGreetingVisible: true, startupGreetingOrientMe: true,
    agentLaunchedAtMs: 10, lastSetup: { atMs: 20, source: "mode" },
  };
  const now = (hasTargetApp, dismissedAt, appShown) =>
    w.__bramOfferNow(status, { hasTargetApp }, false, false, false, false, appShown, false, false, dismissedAt);
  same([now(true, 0), now(true, 20), now(true, 20, true), now(false, 20)], ["", "appShow", "", ""]);
  same(now(true, 15), ""); // an earlier run's dismissal
});

test("a file shared with a started item promises no commit or start the host refuses", () => {
  const w = loadHelpers();
  const line = (id) => ({ members: [id], counts: { added: 1, removed: 0 } });
  w.__bramWlAccepted = { membership: { byPath: { "f.js": { owners: ["a", "b"], perItem: [line("a"), line("b")] } } } };
  const rec = { path: "f.js", added: 2, removed: 0, takeAdded: 2, takeRemoved: 0, sharedWith: ["b"] };
  const says = (id) => [w.__bramFileChangesExplain, w.__bramFileSharedExplain]
    .map((f) => f(rec, { id, changedFiles: [rec] }, [], null).body.split("\n\n").pop());
  const together = "A commit takes the whole file, so this item commits only together with b.";
  same(says("a"), [together, together]);
  same(says("new"), ["Commit a, b first.", "Commit b first."]);
  same(w.__bramOwnedPhrase([{ path: "f.js", owners: ["b"] }], false, true),
    "b is also changing f.js. Commit or Drop b first, or send this change as feedback on it.");
});

test("a send refused at a screen names that screen", () => {
  const w = loadHelpers();
  const said = (shape, provider) => {
    const out = [];
    w.__bramApplySendRestore({ payload: { text: "hi", reason: "prompt-on-screen", shape, provider } }, null, (m) => out.push(m));
    return out[0];
  };
  const shapes = {
    claude: ["claude-login", "claude-theme-picker", "claude-login-menu"],
    codex: ["codex-hooks-manage", "codex-update", "codex-login", "codex-session-lock"],
    opencode: ["opencode-dialog", "opencode-permission", "opencode-question"],
    antigravity: ["antigravity-login", "antigravity-resume-picker", "antigravity-permission", "antigravity-question"],
  };
  for (const [provider, list] of Object.entries(shapes)) {
    for (const shape of list) {
      assert.doesNotMatch(said(shape, provider), /trust|can't answer/, shape);
      assert.match(said(shape, provider), /back in the message box/);
    }
  }
  assert.match(said("folder-trust", "claude"), /^Claude is waiting on a trust prompt/);
  assert.match(said("hooks-trust", "codex"), /^Codex is waiting on a trust prompt/);
  assert.match(said("antigravity-folder-trust", "antigravity"), /trust this folder/);
});

test("after a Workflow choice every agent's banner names its button", () => {
  const w = loadHelpers();
  const says = (activeProvider, wrote, source) =>
    w.__bramSetupPendingMessage({ activeProvider, agentLaunchedAtMs: 1, lastSetup: { atMs: 2, source, wrote } }, 0);
  const wrote = ["/p/.claude/settings.json", "/p/.agents/rules/bram.md", "/h/.codex/config.toml"];
  for (const agent of ["claude", "opencode", "antigravity"]) {
    same(says(agent, wrote, "mode"), "Setup complete. Start a new session to load the instructions.");
  }
  assert.match(says("codex", wrote, "mode"), /Start a new session .* `\/hooks` to trust them/);
  // The general Setup banner keeps its decided text.
  same(says("opencode", wrote, "run"), "Setup complete. OpenCode picks it up as it runs.");
  same(says("antigravity", wrote, "run"), "Setup complete. Restart Bram to load the updated rules.");
  // Codex: config.toml may carry new instructions; nothing listed is nothing changed.
  assert.match(says("codex", wrote, "run"), /Restart Bram .* `\/hooks` to trust them/);
  same(says("codex", ["/p/.claude/settings.json"], "run"), "Setup complete.");
  assert.match(says("codex", ["/p/.claude/bram-conventions.md"], "run"), /Restart Bram/);
});

test("the Setup banner names what's wrong for every agent", () => {
  const w = loadHelpers();
  const reasons = {
    claude: "claude-hook-missing", codex: "codex-hook-missing",
    opencode: "opencode-plugin-missing", antigravity: "antigravity-hook-missing",
  };
  for (const [activeProvider, code] of Object.entries(reasons)) {
    const status = { activeProvider, setupReasons: [code], providerSetupKind: "repo-setup" };
    same(w.__bramSetupBanner(status, "heading"), "Agent Coordination Needs Attention");
    assert.match(w.__bramSetupBanner(status, "text"), /Worklist (isn't|may not be) enforced/);
  }
});

test("what Setup wrote is shown from the project's root, the home config in full", () => {
  const w = loadHelpers();
  const shown = (projectRoot, wrote) => {
    const md = w.__bramSetupRanDetailMarkdown({ projectRoot, lastSetup: { wrote } });
    return [...md.matchAll(/^- `(.*)`$/gm)].map((m) => m[1]);
  };
  same(
    shown("/Users/x/code/app", ["/Users/x/code/app/CLAUDE.md", "/Users/x/.codex/config.toml", "deleted stale Antigravity rule /Users/x/code/app/.agents/rules/a.md"]),
    ["CLAUDE.md", "/Users/x/.codex/config.toml", "deleted stale Antigravity rule .agents/rules/a.md"],
  );
  same(shown("C:\\code\\app", ["C:\\code\\app\\.claude\\settings.json"]), [".claude/settings.json"]);
});

test("files more than one agent reads aren't listed as one agent's", () => {
  const w = loadHelpers();
  const groups = w.__bramSetupRanGroups([
    "/p/.claude/bram-conventions.md", "/p/.claude/bram-reference/orientation.md", "/p/AGENTS.md",
    "/p/.claude/settings.json", "/p/CLAUDE.md", "/h/.codex/config.toml",
  ], "/p");
  same(groups.map((g) => [g.label, g.files.length]), [["Shared", 3], ["Claude", 2], ["Codex", 1]]);
});

test("an agent not known yet isn't taken for Claude", () => {
  const w = loadHelpers();
  assert.match(w.__bramOrientOfferText({ activeProvider: null }), /If the agent is new/);
  assert.match(w.__bramOrientOfferText({ activeProvider: "opencode" }), /If OpenCode is new/);
  const offers = (activeProvider) => w.__bramSetupBannerOffersNewSession({ activeProvider, lastSetup: { source: "mode" } });
  same([offers(null), offers("codex")], [false, true]);
});

test("a free OpenCode model costs nothing without its own row", () => {
  const w = loadHelpers();
  same(w.__bramModelRatesRow(rates, "deepseek-v4.1-flash-free", 0).output, 0);
  same(w.__bramModelRatesRow(rates, "deepseek-v4.1-flash", 0), null);
});

test("Show my app is used up only when the setting is saved", async () => {
  const click = async (ok) => {
    const marks = [];
    const said = [];
    const w = loadHelpers({ globals: { fetch: async () => ({ ok, status: ok ? 200 : 500, text: async () => "settings.json: bad", json: async () => ({}) }) } });
    w.__bramSetProjectMark = (k) => marks.push(k);
    await w.__bramShowMyApp({ error: (m) => said.push(m) });
    return [marks, said.length];
  };
  same(await click(true), [["bram.appShowSent"], 0]);
  same(await click(false), [[], 1]);
});

test("the Files caption follows reads outside the repo and compactions", () => {
  const w = loadHelpers();
  const says = (p) => w.__bramFilesReadsCaption(p);
  const paths = [{ path: "a.txt", reads: 1 }];
  same(says(null), "No files read in this session yet.");
  same(says({ paths: [], elsewhere: 3 }), "0 files read in this session, 3 more outside this repo.");
  says({ paths, compactions: 0 });
  same(says({ paths, compactions: 1 }), "1 file read in this session · 1 compaction.");
});

// Trace lines as the host returns them, `at` seconds in.
const story = (w, lines, kind = "gate") => {
  const t0 = Date.parse("2026-12-01T10:00:00");
  const out = w.__bramStoryTell({ lines: lines.map(([at, cat, text]) => ({ ts: new Date(t0 + at * 1000).toISOString(), cat, text })) });
  return out.filter((r) => r.kind === kind).map((r) => r.text).reverse();
};
const click = (at, fields) => [at, "iframe", "subkind=click " + JSON.stringify(fields)];

test("a queued Commit is told once, when it is delivered", () => {
  const w = loadHelpers();
  const commit = (at, queue) => click(at, { target: "gatebar-commit", count: 1, op: "act", queue });
  const told = story(w, [
    commit(0, "queue"), commit(5, "cancel"), commit(10, "queue"), commit(100, "delivered"),
    [101, "auth-record", "op=write kind=approved ids=[a]"],
    [110, "worklist-commit", "op=committed sha=abcdef1234"],
    [300, "iframe", "subkind=other {}"],
  ]);
  same(told.length, 1);
  assert.match(told[0], /^You clicked Commit on .*committed/);
});

test("the Log names the agent a queued message went to", () => {
  const w = loadHelpers();
  const told = (first) => story(w, first.concat([
    [1, "iframe", 'subkind=queue {"op":"send","mode":"message","id":"q1"}'],
    [300, "iframe", "subkind=other {}"],
  ]), "queue")[0];
  assert.match(told([[0, "turn-state", "op=set provider=codex phase=working"]]), /handed it to Codex\.$/);
  assert.match(told([[0, "turn-state", "op=set provider=opencode phase=working"]]), /handed it to OpenCode\.$/);
  assert.match(told([]), /handed it to the agent\.$/);
});

test("a plan with commits and starts is told as the click it was", () => {
  const w = loadHelpers();
  const told = story(w, [
    click(0, { target: "gatebar-do-recommended", drop: 0, commit: 1, start: 1, resume: 0 }),
    [1, "auth-record", "op=write kind=approved ids=[a,b]"],
    [40, "worklist-commit", "op=committed sha=abcdef1234"],
    [300, "iframe", "subkind=other {}"],
  ]);
  same(told.length, 1);
  assert.match(told[0], /^You clicked Do recommended on .*committed/);
  // A plan of starts alone goes through Start, whose own line is told.
  same(story(w, [click(0, { target: "gatebar-do-recommended", commit: 0, start: 1 }), [300, "iframe", "subkind=other {}"]]), []);
});

test("the freestyle Log quotes the prompt, not the host's notes before it", () => {
  const w = loadHelpers();
  const quoted = (text) => w.__bramStoryPromptLines({ turns: [{ role: "user", ts: "2026-12-01T10:00:00Z", text }] })[0].text;
  assert.match(quoted("[bram: a]\n[bram: b]\n\nhi there"), /^“hi there”/);
  assert.match(quoted("[bram: see [the doc](/x) now]\n\nhi there"), /^“hi there”/);
});

test("only Claude's thinking is told as unreadable and sent again", () => {
  const w = loadHelpers();
  const line = (provider) => w.__bramStackThinkingLine({ provider, measured: { tokens: 1000 }, byKind: [{ kind: "thinking", tokens: 250 }] });
  assert.match(line("claude"), /unreadable to you/);
  for (const p of ["codex", "opencode", "antigravity"]) same(line(p), "Thinking: 250 tokens (25%).");
});

test("the Git dialog's commands commit only the ticked paths", () => {
  const w = loadHelpers();
  same(w.__bramGitCommitCommands(["a.txt", "my notes.md"], "it's in"),
    "$ git add -- a.txt 'my notes.md'\n$ git commit -m 'it'\\''s in' -- a.txt 'my notes.md'");
});

test("the Git dialog's commands do what Commit does for a rename and a staged deletion", () => {
  const w = loadHelpers();
  const wt = { entries: [
    { path: "new name.txt", state: "renamed", staged: true, renamedFrom: "it's old.txt" },
    { path: "gone.txt", state: "deleted", staged: true },
    { path: "rm.txt", state: "deleted", staged: false },
    { path: "kept.txt", state: "deleted", staged: true },
    { path: "kept.txt", state: "untracked", staged: false },
  ] };
  same(w.__bramGitCommitCommands(["new name.txt", "gone.txt", "rm.txt", "kept.txt"], "m", wt),
    "$ git add -- 'new name.txt' rm.txt kept.txt\n" +
    "$ git commit -m 'm' -- 'new name.txt' 'it'\\''s old.txt' gone.txt rm.txt kept.txt");
  same(w.__bramGitCommitCommands(["gone.txt"], "m", wt), "$ git commit -m 'm' -- gone.txt");
});

test("a restart that didn't take says so", () => {
  const w = loadHelpers();
  const says = w.__bramRestartServerMessage;
  assert.match(says({ busy: false, data: { ok: true, port_up: false } }), /didn't answer .* Settings\./);
  same(says({ busy: false, data: { ok: true, port_up: true } }), "");
  same(says({ busy: false, error: "Port 1 is still in use", data: {} }), "Not restarted: Port 1 is still in use");
  same([says(null), says({ busy: true })], ["", ""]);
});

test("History says a commit's id when there is nothing to link to", () => {
  const w = loadHelpers();
  const header = (g) => w.__bramHistoryBlockRows(g)[0];
  const sha = "1a2b3c4d5e6f";
  const local = { commitContextLabel: "Committed solo", commitSha: sha, phases: [{ summary: "1 committed", commitUrl: "`" + sha + "`" }] };
  same([header(local).commitContextLabel, header(local).commitUrl], ["Committed solo · commit 1a2b3c4", ""]);
  const pushed = { commitContextLabel: "Committed solo", commitSha: sha, phases: [{ summary: "1 committed", commitUrl: "https://h/o/r/commit/" + sha }] };
  same(header(pushed).commitContextLabel, "Committed solo");
  same(header({ phases: [] }).commitContextLabel, "");
});

test("a Workflow choice with no agent named yet promises no button", () => {
  const w = loadHelpers();
  const status = { agentLaunchedAtMs: 1, lastSetup: { atMs: 2, source: "mode", wrote: [] } };
  same(w.__bramSetupBannerOffersNewSession(status), false);
  same(w.__bramSetupPendingMessage(status, 0),
    "Setup complete. A button to start a new session appears once the agent has started.");
});

test("an issue or commit link names the project's forge, not the address's guess", () => {
  const w = loadHelpers();
  const url = "https://git.example.org/g/p/-/issues/5";
  const names = (origin, u) => [w.__bramIssueBlockRows({ url: u }, 0, origin)[0].forgeName, w.__bramCommitBlockRows({}, u, origin)[0].forgeName];
  same(names({ forge: "gitlab" }, url), ["GitLab", "GitLab"]);
  same(names({ forge: "github" }, "https://github.com/me/gitlab-tools/issues/5"), ["GitHub", "GitHub"]);
  same(names(undefined, "https://gitlab.com/g/p/-/issues/5"), ["GitLab", "GitLab"]);
});

test('"/" is the Transcript, so it has the Worklist bar', () => {
  const w = loadHelpers();
  same(["/", "/transcript", "/worklist", "/worklist2"].map(w.__bramIsWorklistRoute), [false, false, true, true]);
});

test("a file's language comes from its last extension", () => {
  const w = loadHelpers();
  const lang = w.__bramLangFromHint;
  same(["/p/.claude/settings.json", "/p/a.test.js:12-40", "/home/j.u/p/a.rs:7", "C:\\p\\a.b.py edited", "/p/x.md — wrote 1 line", "/p/x.min.css — wrote 20 lines", "/p/.bram/notes"].map(lang),
    ["json", "javascript", "rust", "python", "markdown", "css", ""]);
});

test("a command isn't split at an escaped semicolon or pipe", () => {
  const w = loadHelpers();
  const split = w.__bramSplitCommandSegments;
  same(split("find . -name x -exec rm {} \\; | wc"), ["find . -name x -exec rm {} \\;", "  | wc"]);
  same(split("grep a\\|b f; echo it\\'s; ls"), ["grep a\\|b f", "  ; echo it\\'s", "  ; ls"]);
  same(split("echo 'a;b' && ls"), ["echo 'a;b'", "  && ls"]);
});

test("mounting a PushSource replays the last event to that one only", async () => {
  const w = loadHelpers();
  w.fetch = async () => ({ ok: true, json: async () => ({ exists: true, payload: { n: 1 }, tsMs: 5 }) });
  const settle = () => new Promise((r) => setTimeout(r, 5));
  const subscribe = w.bramSubscribeTauriEvent("test-event");
  const a = [], b = [];
  subscribe((s) => a.push(s));
  await settle();
  const before = a.length;
  assert.ok(a.some((s) => s.replayed && s.payload.n === 1));
  subscribe((s) => b.push(s));
  await settle();
  same(a.length, before);
  assert.ok(b.some((s) => s.replayed && s.payload.n === 1));
});

test("find counts a repeated or overlapping term as often as it is marked", () => {
  const w = loadHelpers();
  same(["run running", "running run", "foo foo", "run foo", "x"].map((q) => w.__bramCountOccurrences("x running foo", q)), [1, 1, 1, 2, 0]);
  const plan = w.__bramDiffFindPlan([{ segments: [{ text: "x running foo" }] }], "run running", 0, 1);
  same([plan.total, plan.countMatches], [1, true]);
});

test("turning off 'only my messages' returns to the row it was on", () => {
  const w = loadHelpers();
  const all = Array.from({ length: 40 }, (_, i) => ({ kind: i % 10 ? "text" : "user" }));
  const to = (youOnly) => {
    let row;
    w.__bramYouAnchor = 35;
    w.__bramYouOnlyRestore(youOnly, all, { scrollToIndex: (i) => (row = i) }, "");
    return row;
  };
  same([to(true), to(false)], [3, 35]);
});

test("model names read right for every provider", () => {
  const w = loadHelpers();
  same(["claude-fable-5", "claude-haiku-4-5-20251001", "gpt-5.6-sol", "gemini-4-hydrogen-tiered-high", "deepseek-v4.1-flash-free", "opus"].map(w.__bramPrettyModel),
    ["Fable 5", "Haiku 4.5", "GPT-5.6-sol", "Gemini 4 hydrogen tiered high", "Deepseek v4.1 flash free", "Opus"]);
});

test("an issue's folded sections read open while a find is active, with no tags", () => {
  const w = loadHelpers();
  const body = "Hi\n<!-- note -->\n<details>\n<summary><b>Who</b> wrote it</summary>\n\n- one\n\n<details><summary>In</summary>\ntwo\n</details>\n</details>\n\nend";
  const [row] = w.__bramIssueBlockRows({ body, comments: [] }, 0);
  same(row.bodyOpen, "Hi\n\n**Who wrote it**\n\n- one\n\n**In**\n\ntwo\n\nend");
  assert.match(row.bodyFolded, /^> \[!DETAILS\] \*\*Who\*\* wrote it$/m);
  assert.ok(!/<|note/.test(row.bodyFolded));
});

// helpers.js as loaded by a page at `pathname`, with what a click on a link to
// `href` did to the page's own handling of it.
const pageAt = (pathname) => {
  const onClick = [];
  const style = {};
  const w = loadHelpers({
    document: { addEventListener: (type, fn) => type === "click" && onClick.push(fn), documentElement: { style } },
    globals: { location: { pathname, hash: "", href: "" }, localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} } },
  });
  const click = (href) => {
    let prevented = false;
    const a = { getAttribute: (k) => (k === "href" ? href : null), textContent: "x", closest: (s) => (s === "a" ? a : null), tagName: "A" };
    onClick.forEach((fn) => fn({ target: a, preventDefault: () => (prevented = true), stopPropagation: () => {} }));
    return prevented;
  };
  return { w, click, style };
};

test("a target app that loads helpers.js keeps its own links", () => {
  const hrefs = ["/about", "#/users/list.html", "https://example.org/"];
  same(hrefs.map(pageAt("/index.html").click), [false, false, false]);
  same(hrefs.map(pageAt("/tools/index.html").click), [true, true, true]);
});

test("a target app that loads helpers.js keeps its own font size", () => {
  same([pageAt("/index.html").style.fontSize || "", pageAt("/tools/index.html").style.fontSize], ["", "16px"]);
});

test("a .md link the Context tab's memory list doesn't hold opens in the preview", () => {
  const { w, click } = pageAt("/tools/index.html");
  const opened = [];
  w.__bramOpenLocalLink = (r) => opened.push(r.path);
  const memory = [];
  // Context.xmlui's selector.
  w.registerContextMemorySelector((name, href) => (name === "known.md" ? memory.push(name) : w.__bramOpenMarkdownLink(href)));
  assert.ok(click("memory/known.md") && click("docs/authorization.md"));
  same([memory, opened], [["known.md"], ["docs/authorization.md"]]);
});

test("a question row shows the answer from any provider's result", () => {
  const w = loadHelpers();
  const answer = (result, more) => w.__bramQuestionAnswer({ name: "AskUserQuestion", result, ...more });
  // OpenCode's wording, then the pairs Antigravity's export writes.
  assert.equal(answer('User has answered your questions: "Pick a color"="Red". You can now continue with the user\'s answers in mind.'), "Red");
  assert.equal(answer('"Pick a color:"="Red", "Pick sizes:"="Small"'), "Red, Small");
  assert.equal(answer("", { menuAnswer: "Blue" }), "Blue");
  assert.equal(w.__bramQuestionAnswer({ name: "Bash", menuAnswer: "Yes" }), "");
});

test("trust prompts and Antigravity's errors say what to do", () => {
  const w = loadHelpers();
  for (const shape of ["folder-trust", "antigravity-folder-trust"]) {
    assert.match(w.__bramTerminalAttentionText({ shape }), /trust this folder or its settings. Open the terminal/);
  }
  const notice = (text) => w.__bramAgentErrorNotice({ provider: "antigravity", text });
  assert.equal(notice("Internal error."), "Antigravity reported an error: Internal error. Send your message again.");
  assert.match(notice("Quota reached. Resets in 125h7m40s."), /7m40s\. Send your message again once the quota resets\.$/);
});

test("a held item says what unlocks it, and only Claude's stuck subagent gets Stop", () => {
  const w = loadHelpers();
  const claim = (more) => ({ delegated: [{ agentId: "a1", ids: ["x"], sessionId: "s", ...more }] });
  const roster = { sessionId: "s" };
  // Codex's and Antigravity's holds outlast the child: no "when it stops".
  assert.match(w.__bramDelegatedWhy(claim({ agentId: "dispatch-1" }), ["x"], roster), /unlocks when that work is handed back/);
  const stuck = { deferral: { stalled: true, quietMs: 1200000, basis: "age" } };
  assert.ok(w.__bramDelegatedStopShown(claim(stuck), ["x"], roster));
  const opencode = claim({ ...stuck, agentType: "OpenCode" });
  assert.ok(!w.__bramDelegatedStopShown(opencode, ["x"], roster));
  assert.match(w.__bramDelegatedWhy(opencode, ["x"], roster), /for 20 minutes now\. Release if/);
});

test("a History link finds an item past the tab's rows", () => {
  const w = loadHelpers();
  const id = (...a) => (w.__bramHistoryEntry(...a) || {}).id;
  same([id("new", [{ id: "new" }], null), id("old", [{ id: "new" }], [{ id: "new" }, { id: "old" }]), id("", [{ id: "" }], null), id("gone", undefined, undefined)], ["new", "old", undefined, undefined]);
});

test("voice setup gives each platform its own commands", () => {
  const w = loadHelpers();
  const view = (platform, missing) => w.__bramVoiceSetupView({ blocking: true, missing, report: { platform } });
  const all = ["whisper-server", "model", "ffmpeg"];
  const text = (v) => v.commands.map((c) => c.text).join("\n");
  const win = view("windows", all);
  assert.ok(!/brew|mkdir -p|\\\n/.test(text(win)));
  assert.match(text(win), /^winget install Gyan\.FFmpeg\nmkdir -Force "\$env:LOCALAPPDATA\\Programs\\whisper"\n/);
  assert.match(text(win), /^curl\.exe -L -o "\$env:USERPROFILE\\.*ggml-small\.en\.bin" https:/m);
  assert.match(win.intro, /then relaunch Bram and click/);
  same([win.after, view("windows", ["model"]).after, view("macos", all).after], ["Then relaunch Bram and click 🎤 again.", "Then click 🎤 again.", "Then click 🎤 again."]);
  assert.match(text(view("macos", all)), /^brew install whisper-cpp ffmpeg\nmkdir -p /);
  assert.match(text(view("linux", all)), /apt install -y ffmpeg/);
});

// The six that leave fenced code alone, each with a line it rewrites outside it.
const fenceReaders = {
  __bramStripMarkdownComments: "a <!-- c --> b",
  __bramImgTagsToMarkdown: '<img src="a.png">',
  __bramDetailsToMarkdown: "<details><summary>S</summary></details>",
  __bramLinkTargetsForRender: "[a](C:/x.md)",
  __bramHardBreaks: "p",
  __bramStackMdDemote: "# H",
};
for (const [name, p] of Object.entries(fenceReaders)) {
  test(name + " rewrites only outside a code fence", () => {
    const w = loadHelpers();
    // How many of the probe lines came through untouched.
    const kept = (...lines) => w[name]([...lines, "q"].join("\n")).split("\n").filter((l) => l === p).length;
    assert.strictEqual(kept(p), 0, "outside any fence");
    assert.strictEqual(kept("````", "```", p, "```", p, "````", p), 2, "a longer fence around a shorter one");
    assert.strictEqual(kept("~~~", "```", p, "~~~", p), 1, "one kind of fence around the other");
    assert.strictEqual(kept("```", p, "", p), 2, "an unclosed fence");
    assert.strictEqual(kept("   ```", p, "   ```", p), 1, "an indented fence");
    assert.strictEqual(kept("    ```", p), 0, "four spaces is not a fence");
    assert.strictEqual(kept("```", p, "``` not a close", p), 2, "text after a closing fence");
    assert.strictEqual(kept("``` a`b", p), 0, "a backtick in the info string");
  });
}

test("a code fence in a list item is one, and ends with the item", () => {
  const w = loadHelpers();
  const code = (...lines) => w.__bramFencedLines(lines).map(Number).join("");
  assert.strictEqual(code("- a", "  - b", "", "    ```", "    x", "    ```", "y"), "0001110");
  assert.strictEqual(code("10. a", "", "    ```", "", "    x", "    ```"), "001111");
  assert.strictEqual(code("- ```js", "  x", "  ```", "y"), "1110");
  assert.strictEqual(code("1. a", "   ```", "   x", "y"), "0110");
  assert.strictEqual(code("- a", "", "      ```", "x"), "0000");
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
