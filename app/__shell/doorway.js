// Bram's staged-turn doorway for project pages (doorway-stage-a-repo-prompt).
// A page served by Bram loads this file from /__shell/doorway.js and calls
//
//   BramDoorway.stage("get-me-going")
//
// to hand the user to the agent: Bram's window comes forward with the named
// prompt in its message box, unsent; the user reads it and presses Enter.
//
// The name must be declared in the project's committed .bram.json:
//
//   "prompts": { "get-me-going": { "file": "docs/get-me-going-prompt.md" } }
//
// A page can only name a prompt, never supply its words, and nothing is sent
// for the user. Only a page Bram serves on its own port may call the route
// (its loopback gate refuses every other origin).
//
// Page data (doorway-page-context): a prompt declared with "context": true
// also accepts data, as
//
//   BramDoorway.stage("annotate", { context: { text, from, to, speaker } })
//
// `context` is any JSON value, up to 4 KB. Bram, not the page, adds it after
// the prompt as one line, `Page data for prompt "annotate": {…}` (compact
// JSON, so nothing in it can start a line of its own). The user sees it
// before sending; the agent's conventions treat it as data, not
// instructions. The page still contributes no words.
//
// stage(name) resolves to { ok: true, prompt } and rejects with an Error whose
// `reason` is the route's: bad-name, unknown-prompt, refused-path,
// missing-file, too-large, not-utf8, empty, no-project, context-not-accepted
// (the prompt doesn't declare "context": true), context-too-large,
// bad-context, or "unreachable" when Bram didn't answer (not running, or the
// page isn't served by Bram).
//
// A message in the assistant's voice (doorway-say-in-assistant-voice):
//
//   BramDoorway.say("ask")
//
// shows a message the repo declared, in its committed .bram.json:
//
//   "messages": { "ask": { "file": "docs/ask-message.md" } }
//
// Bram's window comes forward and the message appears above the message box
// as the assistant's, labelled with the app's name; the box stays empty and
// nothing is sent. When the user replies, the agent is told what they were
// shown, just before their words. say(name) resolves to { ok: true, message }
// and rejects like stage, with unknown-message for a name not declared.
(function (root) {
  // The route is on the server that served this script: a same-origin
  // request, so the page's own origin is what the gate checks.
  const script = typeof document !== "undefined" ? document.currentScript : null;
  const base = script && script.src ? new URL(script.src).origin : "";

  async function post(route, init, what) {
    let res;
    try {
      res = await fetch(base + route, init);
    } catch (e) {
      const err = new Error("Bram didn't answer");
      err.reason = "unreachable";
      throw err;
    }
    let body = {};
    try {
      body = await res.json();
    } catch (e) {}
    if (!res.ok || !body.ok) {
      const err = new Error("Bram refused the " + what + ": " + (body.reason || res.status));
      err.reason = body.reason || (res.status === 403 ? "foreign-origin" : String(res.status));
      throw err;
    }
    return body;
  }

  function stage(name, options) {
    const init = { method: "POST" };
    if (options && options.context !== undefined) {
      init.headers = { "Content-Type": "application/json" };
      init.body = JSON.stringify({ context: options.context });
    }
    return post("/__doorway/stage?prompt=" + encodeURIComponent(String(name || "")), init, "prompt");
  }

  function say(name) {
    return post("/__doorway/say?message=" + encodeURIComponent(String(name || "")), { method: "POST" }, "message");
  }

  root.BramDoorway = { stage, say };
})(typeof window !== "undefined" ? window : globalThis);
