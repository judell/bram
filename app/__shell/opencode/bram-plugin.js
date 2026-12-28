// bram-managed: Bram Setup seeds this file as .opencode/plugins/bram.js and
// refreshes it on every Setup, so edits to the installed copy don't last.
// Source: app/__shell/opencode/bram-plugin.js in the Bram repo.
//
// opencode-worklist-guard: OpenCode's counterpart of the PreToolUse hook Bram
// registers for Claude and Codex. Before each tool call that can change the
// project, it asks Bram's guard (~/.bram/bram-guard guard opencode-worklist)
// and throws when the answer is not an allow; a throwing execute.before
// refuses the call and the model reads the message. It fails closed: no
// guard, no answer, or an unreadable answer is a deny.
//
// opencode-turn-lifecycle: it also forwards this project's turn boundaries
// from OpenCode's event bus to Bram (POST /__opencode/event), since OpenCode
// writes no transcript file Bram can watch for them. opencode-permission-menu
// added its permission prompts and their answers, so the pane can show the
// question OpenCode is asking in the terminal.
//
// opencode-edit-advisory: after an edit lands, execute.after asks the guard
// (`guard opencode-after`) whether it touched a file outside the items this
// turn is addressed to, and adds Bram's note to the result OpenCode's model
// reads. Advisory only: it never blocks.
import { spawn } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, sep } from "node:path";
import { fileURLToPath } from "node:url";

// <root>/.opencode/plugins/bram.js. Plugins run inside OpenCode's background
// service, whose cwd and environment belong to whatever started it, so the
// project root comes from this file's own location (symlinks resolved, as
// OpenCode reports session directories).
const ROOT = (() => {
  const root = dirname(dirname(dirname(fileURLToPath(import.meta.url))));
  try { return realpathSync(root); } catch { return root; }
})();
const GUARD = join(
  homedir(),
  ".bram",
  process.platform === "win32" ? "bram-guard.exe" : "bram-guard",
);
const GUARD_TIMEOUT_MS = 15000;
// Bram's per-project state folder: `.bram/` (issue #469). Since 0.8.7 a
// project's state is moved there at startup, or its start is held, so the
// pre-0.8.4 `resources/` is never read.
function statePath(name) {
  return join(ROOT, ".bram", name);
}
// Built-in tools that can't change the project. Everything else goes to the
// guard, which allows what it has no rule for; MCP calls go as MCP calls
// (mcpIdentity below), so its MCP rule applies.
const READ_ONLY_TOOLS = new Set([
  "read",
  "glob",
  "grep",
  "list",
  "webfetch",
  "websearch",
  "todowrite",
  "todoread",
  "question",
  "skill",
  "lsp",
]);

function deny(message) {
  return { allow: false, message };
}

// A committed copy of this file reaches clones where Bram was never set up.
// There, with no guard and no Bram marker, it stays out of the way, as the
// guard itself does in an unmanaged repo. With the marker present a missing
// guard is a broken install, and that denies.
function bramManagedHere() {
  return existsSync(statePath(".worklist-authorization.json"));
}

// opencode-mcp-guard: OpenCode 2.1.4 runs MCP tools through code mode, and
// each MCP call reaches execute.before as `<server>_<tool>`. The tool list
// gives a tool's namespace, but built-ins have namespaces too ("opencode",
// "browser"), so it counts as MCP only when the namespace is a server the
// MCP list names. Then the guard judges it as Claude's MCP calls are judged.
// A failed lookup leaves the call as it was before this check.
async function mcpIdentity(api, toolId) {
  try {
    const entry = ((await api.tool.list()) || []).find((t) => t && t.id === toolId);
    const namespace = entry && entry.options && entry.options.namespace;
    if (!namespace || typeof entry.name !== "string") return null;
    const listed = await api.mcp.list();
    const servers = Array.isArray(listed) ? listed : (listed && listed.data) || [];
    return servers.some((s) => s && s.name === namespace)
      ? { server: namespace, tool: entry.name }
      : null;
  } catch {
    return null;
  }
}

// guard-subagent-identity: the guard's subagent rules (no Worklist lifecycle
// calls, no Worklist edits) act on an `agent_id`, so each call says whether its
// session is a child. `evt.agent` alone doesn't prove it: the main session
// runs as "build" and a user can switch it to any agent. A child session has a
// `parentID`; `api.session.get({ sessionID })` returns the session object
// itself (OpenCode 2.4.3; a `{data}` wrapper is accepted too) with `parentID`
// set for a child and absent for a top-level session. A session's parent never
// changes, so both answers are cached for the plugin's life. A failure is
// never cached: the call goes without an `agent_id` (judged as a main-session
// call, as before this check) and carries `identityFault`, which the guard
// writes to its breadcrumb log (hook-events.log).
const IDENTITY_TIMEOUT_MS = 1000;
const parents = new Map(); // sessionID -> parentID, "" for a top-level session

async function sessionIdentity(api, sessionID) {
  if (typeof sessionID !== "string" || !sessionID) return { fault: "no-session-id" };
  if (parents.has(sessionID)) return { parentID: parents.get(sessionID) };
  let timer;
  try {
    const got = await Promise.race([
      api.session.get({ sessionID }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error("timeout")), IDENTITY_TIMEOUT_MS);
      }),
    ]);
    const session = (got && got.data) || got;
    if (!session || session.id !== sessionID) return { fault: "unexpected-session-shape" };
    const parentID = typeof session.parentID === "string" ? session.parentID : "";
    parents.set(sessionID, parentID);
    return { parentID };
  } catch (e) {
    return { fault: String((e && e.message) || e).slice(0, 80) };
  } finally {
    clearTimeout(timer);
  }
}

// The fields a guard payload carries for the call's session identity.
async function identityFields(api, evt) {
  const id = await sessionIdentity(api, evt.sessionID);
  if (id.fault) return { identityFault: id.fault };
  return id.parentID ? { agent_id: evt.sessionID } : {};
}

function askGuard(evt, mcp, identity) {
  if (!existsSync(GUARD) && !bramManagedHere()) {
    return Promise.resolve({ allow: true, message: "" });
  }
  const payload = JSON.stringify({
    tool: evt.tool,
    input: evt.input,
    sessionID: evt.sessionID,
    agent: evt.agent,
    cwd: ROOT,
    ...(mcp ? { mcp } : {}),
    ...identity,
  });
  return new Promise((resolve) => {
    let child;
    try {
      child = spawn(GUARD, ["guard", "opencode-worklist"], {
        cwd: ROOT,
        stdio: ["pipe", "pipe", "pipe"],
        timeout: GUARD_TIMEOUT_MS,
      });
    } catch (e) {
      resolve(deny(`Blocked: Bram's worklist guard could not start (${e.message}). Run Setup in Bram, then retry.`));
      return;
    }
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => { out += d; });
    child.stderr.on("data", (d) => { err += d; });
    child.on("error", (e) => {
      resolve(deny(`Blocked: Bram's worklist guard could not run (${e.message}). Run Setup in Bram, then retry.`));
    });
    child.on("close", () => {
      const line = out.trim().split("\n").pop() || "";
      let answer = null;
      try { answer = JSON.parse(line); } catch {}
      if (!answer || (answer.decision !== "allow" && answer.decision !== "deny")) {
        const detail = err.trim().slice(0, 300);
        resolve(deny(
          "Blocked: Bram's worklist guard gave no decision, so the call is denied by default. " +
          "This is a guard or install problem, not a policy decision; run Setup in Bram." +
          (detail ? ` Guard said: ${detail}` : ""),
        ));
        return;
      }
      resolve({ allow: answer.decision === "allow", message: answer.message || "Blocked by Bram's worklist guard." });
    });
    child.stdin.on("error", () => {});
    child.stdin.end(payload);
  });
}

// --- edit advisory -------------------------------------------------------------

// opencode-edit-advisory: Claude and Codex are told, once an edit lands, when it
// touched a file the items this turn is addressed to don't list (their
// PostToolUse additionalContext). OpenCode's model reads a tool result's
// `content` parts: in the 2026-10-26 spike a text part appended here was quoted
// back as part of the write's and edit's output. So the guard's note goes
// there. The edit has already happened, so nothing here blocks, and any failure
// adds nothing.
const EDIT_TOOLS = new Set(["edit", "write", "patch"]);
// The model waits on this after every edit; the guard answers in milliseconds.
const ADVISORY_TIMEOUT_MS = 3000;

function askAdvisory(evt, identity) {
  if (!existsSync(GUARD)) return Promise.resolve(null);
  const payload = JSON.stringify({
    tool: evt.tool,
    input: evt.input,
    sessionID: evt.sessionID,
    agent: evt.agent,
    cwd: ROOT,
    ...identity,
  });
  return new Promise((resolve) => {
    let child;
    try {
      child = spawn(GUARD, ["guard", "opencode-after"], {
        cwd: ROOT,
        stdio: ["pipe", "pipe", "ignore"],
        timeout: ADVISORY_TIMEOUT_MS,
      });
    } catch {
      resolve(null);
      return;
    }
    let out = "";
    child.stdout.on("data", (d) => { out += d; });
    child.on("error", () => resolve(null));
    child.on("close", () => {
      let answer = null;
      try { answer = JSON.parse(out.trim().split("\n").pop() || ""); } catch {}
      resolve(answer && typeof answer.advisory === "string" && answer.advisory ? answer.advisory : null);
    });
    child.stdin.on("error", () => {});
    child.stdin.end(payload);
  });
}

// --- turn boundaries ---------------------------------------------------------

const FORWARDED = new Set([
  "session.execution.started",
  "session.inbox.delivered",
  // opencode-sessions-browser: each completed step adds to the transcript
  // Bram shows, so it refreshes as the turn goes rather than only at its end.
  "session.step.ended",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  // retry-banner-codex-opencode: a model call that failed is scheduled to be
  // retried (attempt, error), and the next step starting means it went
  // through; the banner shows the one and clears on the other.
  "session.retry.scheduled",
  "session.step.started",
  // The compaction banner: OpenCode's screen isn't read for it.
  "session.compaction.started",
  "session.compaction.ended",
  "session.compaction.failed",
  // opencode-permission-menu: the request (sent whole, as Bram builds the
  // pane's menu from it) and its answer, which clears that menu.
  "permission.asked",
  "permission.replied",
  // opencode-question-card: a question tool's form, whole, and how it closed.
  "form.created",
  "form.replied",
  "form.cancelled",
]);

// Read per event: Bram writes a new port each time it starts.
function bramPort() {
  try {
    return Number(readFileSync(statePath(".bram-port"), "utf8").trim()) || 0;
  } catch {
    return 0;
  }
}

async function postEvent(body) {
  const port = bramPort();
  if (!port) return;
  try {
    await fetch(`http://127.0.0.1:${port}/__opencode/event`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(2000),
    });
  } catch {
    // Bram is down or restarting; a missed boundary is recovered by the next.
  }
}

function inProject(dir) {
  return typeof dir === "string" && (dir === ROOT || dir.startsWith(ROOT + sep));
}

// A child can outlive the parent's turn. Only its boundaries go to Bram.
// Execution events carry no directory; a session's created and enqueued
// events do, and come first.
async function forwardTurns(api) {
  const ours = new Set();
  let chain = Promise.resolve();
  for await (const evt of api.event.subscribe()) {
    const data = (evt && evt.data) || {};
    // form.created nests its session inside the form.
    const sid = data.sessionID || (data.form && data.form.sessionID);
    if (!sid) continue;
    if (evt.type === "session.created") {
      // Seeds the identity cache; a failed or missed lookup is not the only way to learn it.
      parents.set(sid, typeof data.parentID === "string" ? data.parentID : "");
    }
    const dir = (evt.location && evt.location.directory) || (data.location && data.location.directory);
    if (inProject(dir) || (!dir && ours.has(parents.get(sid)))) ours.add(sid);
    const created = evt.type === "session.created";
    if (!ours.has(sid) || !(created ? data.parentID : FORWARDED.has(evt.type))) continue;
    // Chained so the host sees boundaries in order; never awaited here, so
    // a slow or absent Bram can't hold up OpenCode's event stream.
    const body = { type: evt.type, sessionID: sid, at: evt.created };
    // opencode-session-own-terminal: Bram launches OpenCode --standalone, so
    // this plugin inherits its terminal's token, and another OpenCode has
    // none. The shared service (ppid 1) can hold a token too, from whichever
    // terminal started it, while serving every OpenCode, so it never sends one.
    if (process.env.BRAM_MENU_TOKEN && process.ppid !== 1) {
      body.bram_token = process.env.BRAM_MENU_TOKEN;
    }
    if (evt.type === "session.retry.scheduled") {
      const err = data.error;
      body.retry = {
        attempt: data.attempt,
        errorType: err && typeof err === "object" ? err.type : undefined,
      };
    }
    if (evt.type.startsWith("permission.")) body.permission = data;
    if (evt.type.startsWith("form.")) body.form = data;
    chain = chain.then(async () => {
      // A resumed session may predate this subscription. Never guess that
      // an unidentified execution belongs to the main session.
      const { parentID, fault } = await sessionIdentity(api, sid);
      if (fault) return;
      if (parentID) {
        if (!created && !evt.type.startsWith("session.execution.")) return;
        body.parentID = parentID;
      }
      await postEvent(body);
    });
  }
}

export default {
  id: "bram.worklist-guard",
  setup(api) {
    api.tool.hook("execute.before", async (evt) => {
      if (READ_ONLY_TOOLS.has(evt.tool)) return;
      const verdict = await askGuard(evt, await mcpIdentity(api, evt.tool), await identityFields(api, evt));
      if (!verdict.allow) throw new Error(verdict.message);
    });
    // Never throws: a failing execute.after must not turn a finished edit
    // into a failed one.
    api.tool.hook("execute.after", async (evt) => {
      try {
        if (!EDIT_TOOLS.has(evt.tool) || evt.status !== "completed") return;
        const content = evt.result && evt.result.content;
        if (!Array.isArray(content)) return;
        const note = await askAdvisory(evt, await identityFields(api, evt));
        if (note) content.push({ type: "text", text: note });
      } catch {}
    });
    forwardTurns(api).catch(() => {});
  },
};
