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
  const capture = {}; // the live loop's audio node; hear() feeds it
  const audioNode = () => ({ connect: () => {}, disconnect: () => {}, gain: {}, port: capture });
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
      FormData,
      Float32Array,
      ArrayBuffer,
      DataView,
      AbortController,
      AudioWorkletNode: function () {
        return audioNode();
      },
      AudioContext: class {
        sampleRate = 16000;
        audioWorklet = { addModule: async () => {} };
        createMediaStreamSource = audioNode;
        createGain = audioNode;
        close() {}
      },
    },
  });
  w.document.getElementById = (id) =>
    id === "tools-pane" ? { contentWindow: { postMessage: (m) => notices.push(m) } } : null;
  const pane = { closed: false, postMessage: (m) => posted.push(m) };
  const send = (kind, requestId, source = pane) =>
    onMessage.forEach((fn) => fn({ data: { type: "right-pane", kind, requestId, target: "message-agent" }, source }));
  const hear = (seconds, level = 0.1) =>
    capture.onmessage({ data: new Float32Array(16000 * seconds).fill(level) });
  const runTimers = () => {
    const due = [...long.values()];
    long.clear();
    due.forEach((fn) => fn());
  };
  return { w, send, posted, notices, tracks, pane, runTimers, hear, types: () => posted.map((m) => m.type) };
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

test("a long dictation is not cut off, and a quiet one is asked to stop", async () => {
  const h = shell({ server: async () => ({ ok: true, status: 200, json: async () => ({ text: "Still here." }) }) });
  h.send("voice-start", "v1");
  await wait(50);
  h.hear(2);
  await wait(700); // a live window
  assert.ok(h.types().includes("voice-into-partial"));
  h.runTimers(); // five minutes in
  assert.deepStrictEqual(h.tracks.map((t) => t.stopped), [false]);
  assert.ok(!h.types().includes("voice-stop-request"));
  h.runTimers(); // five more, with nothing said
  assert.strictEqual(h.posted.at(-1).type, "voice-stop-request");
  h.send("voice-stop", "v1"); // the pane's answer
  await wait(50);
  assert.strictEqual(h.posted.find((m) => m.type === "voice-into-result").transcript, "Still here.");
  assert.deepStrictEqual(h.tracks.map((t) => t.stopped), [true]);
});

test("a last window that fails at Stop is said, and the rest is delivered", async () => {
  let up = true;
  const h = shell({
    server: async () => ({ ok: up, status: up ? 200 : 500, json: async () => ({ text: "First part.", error: up ? undefined : "down" }) }),
  });
  h.send("voice-start", "v1");
  await wait(50);
  h.hear(2);
  h.hear(1.3, 0.0001); // a pause closes the first window
  await wait(700);
  up = false;
  h.hear(1);
  h.send("voice-stop", "v1");
  await wait(100);
  assert.strictEqual(h.posted.find((m) => m.type === "voice-into-result").transcript, "First part.");
  assert.deepStrictEqual(h.notices.map((n) => n.kind), ["transcription-failed"]);
});

test("a recording whose page is gone is dropped at the first check", async () => {
  const h = shell();
  h.send("voice-start", "v1");
  await wait(50);
  h.pane.closed = true;
  h.runTimers();
  assert.deepStrictEqual(h.tracks.map((t) => t.stopped), [true]);
  h.send("voice-start", "v2", { closed: false, postMessage: () => {} });
  await wait(50);
  assert.strictEqual(h.tracks.length, 2);
});

// A project page's dictation, on the same stub microphone.
const attached = (h) => {
  const states = [];
  const d = h.w.BramDictation.attach({ get: () => "", set: () => {}, onState: (s) => states.push(s) });
  return { d, states };
};

test("a page is told it is recording when the mic delivers sound", async () => {
  const h = shell();
  const { d, states } = attached(h);
  assert.strictEqual(await d.start(), true);
  h.hear(0.3, 0); // a fresh mic's zeros
  assert.deepStrictEqual(states, ["starting"]);
  h.hear(0.3, 0.001);
  assert.deepStrictEqual(states, ["starting", "recording"]);
  await d.stop();
  assert.deepStrictEqual(states, ["starting", "recording", "processing", "idle"]);
});

test("a page's stop while the mic is opening cancels it", async () => {
  let open;
  const h = shell({ mic: (newStream) => new Promise((r) => (open = () => r(newStream()))) });
  const { d, states } = attached(h);
  const started = d.start();
  await wait(20);
  assert.strictEqual(await d.stop(), "");
  open();
  assert.strictEqual(await started, false);
  assert.strictEqual(d.recording, false);
  assert.deepStrictEqual(h.tracks.map((t) => t.stopped), [true]);
  assert.deepStrictEqual(states, ["starting", "idle"]);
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
