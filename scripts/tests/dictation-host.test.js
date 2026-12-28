// Shell-side dictation tests: the REAL app/main.js under a stub window, driven
// by the messages a pane sends. The microphone, the recorder and the speech
// server are stubs. Run: node scripts/tests/dictation-host.test.js
const assert = require("node:assert");
const loadHelpers = require("./helpers-window.js");

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// `invoke` answers host commands, `server` the speech server's requests,
// `mic` getUserMedia. Timers of a minute or more only fire through runTimers.
const shell = ({ invoke = async () => undefined, server = async () => ({ ok: true, status: 200 }), mic } = {}) => {
  const onMessage = [];
  const posted = [];
  const notices = [];
  const tracks = [];
  const long = new Map();
  const newStream = () => {
    const track = { stopped: false, stop: () => (track.stopped = true) };
    tracks.push(track);
    return { getTracks: () => [track], getAudioTracks: () => [track] };
  };
  class MediaRecorder {
    constructor() {
      this.state = "inactive";
    }
    start() {
      this.state = "recording";
    }
    stop() {
      this.state = "inactive";
      if (this.onstop) this.onstop();
    }
  }
  const w = loadHelpers({
    scripts: ["dictation.js", "../main.js"],
    globals: {
      __TAURI__: { core: { invoke, Channel: class {} }, event: { listen: async () => () => {} } },
      navigator: {
        userAgent: "Macintosh",
        mediaDevices: { getUserMedia: async () => (mic ? mic(newStream) : newStream()) },
      },
      localStorage: { getItem: () => null, setItem: () => {}, removeItem: () => {} },
      addEventListener: (type, fn) => type === "message" && onMessage.push(fn),
      setTimeout: (fn, ms) => {
        if (ms < 60000) return setTimeout(fn, ms);
        const id = {};
        long.set(id, fn);
        return id;
      },
      clearTimeout: (id) => (long.delete(id) ? undefined : clearTimeout(id)),
      fetch: async (url) => (String(url).includes(":18080") ? server() : { ok: false, status: 0, json: async () => ({}) }),
      MediaRecorder,
      Blob,
    },
  });
  w.document.getElementById = (id) =>
    id === "tools-pane" ? { contentWindow: { postMessage: (m) => notices.push(m) } } : null;
  const pane = { closed: false, postMessage: (m) => posted.push(m) };
  const send = (kind, requestId, source = pane) =>
    onMessage.forEach((fn) => fn({ data: { type: "right-pane", kind, requestId, target: "message-agent" }, source }));
  const runTimers = () => {
    const due = [...long.values()];
    long.clear();
    due.forEach((fn) => fn());
  };
  return { w, send, posted, notices, tracks, pane, runTimers, types: () => posted.map((m) => m.type) };
};

const tests = [];
const test = (name, fn) => tests.push({ name, fn });

test("a dictation that can't start tells the pane so before it goes idle", async () => {
  const h = shell({ mic: () => Promise.reject(new Error("denied")) });
  h.send("voice-start", "v1");
  await wait(20);
  // The pane's idle handler drops the listener that waits for the result.
  assert.deepStrictEqual(h.types(), ["voice-into-result", "voice-state"]);
});

test("a stop while the mic is opening leaves no mic on", async () => {
  let open;
  const h = shell({ mic: (newStream) => new Promise((r) => (open = () => r(newStream()))) });
  h.send("voice-start", "v1");
  await wait(20);
  h.send("voice-stop", "v1"); // Enter sent the message meanwhile
  open();
  await wait(20);
  assert.deepStrictEqual(h.tracks.map((t) => t.stopped), [true]);
  // Nor does a stop while the speech server is being reached open it.
  let answer;
  const g = shell({ server: () => new Promise((r) => (answer = () => r({ ok: true, status: 200 }))) });
  g.send("voice-start", "v1");
  await wait(20);
  g.send("voice-stop", "v1");
  answer();
  await wait(20);
  assert.strictEqual(g.tracks.length, 0);
});

// What whisper_status says of a server still loading its model: running on
// macOS and Linux, not running but with a pid on Windows.
for (const [os, status] of [["macOS", { running: true, pid: 7 }], ["Windows", { running: false, pid: 7 }]]) {
  test("a server still loading its model is waited for on " + os, async () => {
    let requests = 0;
    const h = shell({
      invoke: async (cmd) => {
        if (cmd === "whisper_status") return status;
        if (cmd === "whisper_start") throw "whisper-server already running";
      },
      server: async () => {
        if (++requests < 3) throw new Error("refused");
        return { ok: true, status: 200 };
      },
    });
    h.send("voice-start", "v1");
    await wait(100);
    assert.strictEqual(h.tracks.length, 0);
    await wait(500);
    assert.strictEqual(h.tracks.length, 1);
    assert.deepStrictEqual(h.notices.filter((n) => n.type === "bram-whisper-unavailable"), []);
  });
}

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
