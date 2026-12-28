import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

// render-context-stack-details: what the Context detail pane formats, and
// what it leaves as exact text.
const helpers = readFileSync(new URL("../app/__shell/helpers.js", import.meta.url), "utf8");
const window = {};
for (const name of [
  "FenceMarkdown", "LangFromHint", "StackBytes", "StackBlockBody", "StackMdCode", "StackMdParse",
  "StackMdLooksMarkdown", "StackMdDemote", "StackMdTool", "StackMdToolList", "StackMdToolCall",
  "StackBlockMarkdown", "StackFileMarkdown",
]) {
  const start = helpers.indexOf("window.__bram" + name + " = function");
  assert.ok(start >= 0, name);
  vm.runInNewContext(helpers.slice(start, helpers.indexOf("\n};", start) + 3), { window });
}
const md = (block, text) => window.__bramStackBlockMarkdown(block, { text });

const tools = Array.from({ length: 21 }, (_, n) => ({
  name: "tool_" + n,
  description: "Does thing " + n + ".\n\n# Usage\n\n- one\n- two\n\n```\n# not a heading\n```",
  input_schema: { type: "object", properties: { path: { type: "string" } } },
  defer_loading: n === 3 ? true : undefined,
}));

test("21 tool definitions each get a heading, a description and a schema", () => {
  const out = md({ kind: "harness", label: "Tool definitions (21)" }, JSON.stringify(tools, null, 2));
  assert.equal((out.match(/^## `tool_\d+`$/gm) || []).length, 21);
  assert.match(out, /^\*\*21 entries:\*\* `tool_0` · `tool_1`/);
  assert.equal((out.match(/^\*\*Schema\*\*$/gm) || []).length, 21);
  assert.match(out, /```json\n\{\n  "type": "object"/);
  // A description's own heading sits under the tool's name; a "#" line in
  // its fenced code is left alone.
  assert.equal((out.match(/^#### Usage$/gm) || []).length, 21);
  assert.equal((out.match(/^# not a heading$/gm) || []).length, 21);
  assert.equal((out.match(/^\*\*Other fields\*\*$/gm) || []).length, 1);
});

test("Codex namespaces list their tools a level down", () => {
  const out = md({ kind: "attachment", label: "Tools added: exec, now" }, JSON.stringify([
    { type: "namespace", name: "functions", description: "", tools: [{ type: "custom", name: "exec", description: "x" }] },
    { type: "namespace", name: "clock", tools: [{ type: "function", name: "now" }] },
  ]));
  assert.match(out, /^## `functions`$/m);
  assert.match(out, /^### `exec`$/m);
  assert.match(out, /^### `now`$/m);
});

test("a tool call shows its command unescaped and the rest as JSON", () => {
  const input = { command: "ls -la\necho \"done\"", description: "List files" };
  const out = md({ kind: "tool-call", label: "Bash: List files" }, "Bash\n" + JSON.stringify(input, null, 2));
  assert.match(out, /^### `Bash`$/m);
  assert.match(out, /```bash\nls -la\necho "done"\n```/);
  assert.match(out, /```json\n\{\n  "description": "List files"\n\}\n```/);
});

test("a written file's content is highlighted by its path", () => {
  const input = { file_path: "/x/a.rs", content: "fn main() {\n}\n" };
  const out = md({ kind: "tool-call" }, "Write\n" + JSON.stringify(input, null, 2));
  assert.match(out, /```rust\nfn main\(\) \{\n\}\n\n```/);
});

test("the other providers' spellings read the same", () => {
  for (const [name, key] of [["shell", "cmd"], ["run_command", "CommandLine"], ["bash", "command"]]) {
    assert.match(md({ kind: "tool-call" }, name + "\n" + JSON.stringify({ [key]: "ls\necho 1" })), /```bash\nls\necho 1\n```/);
  }
  for (const input of [{ filePath: "/x/a.rs", content: "a\nb" }, { Path: "/x/a.rs", Content: "a\nb" }]) {
    assert.match(md({ kind: "tool-call" }, "write\n" + JSON.stringify(input)), /```rust\na\nb\n```/);
  }
});

test("Markdown prose renders as Markdown; plain prose stays exact", () => {
  const prose = "# Harness\n\n - one\n - two\n";
  assert.equal(md({ kind: "harness" }, prose), prose);
  assert.equal(md({ kind: "user" }, "just a line\nand another, no structure"), "");
  assert.equal(md({ kind: "agent" }, "See **this** now."), "See **this** now.");
});

test("JSON is indented; incomplete JSON and JSON lines stay exact", () => {
  assert.equal(md({ kind: "tool-result" }, '{"a":[1,2]}'), '```json\n{\n  "a": [\n    1,\n    2\n  ]\n}\n```');
  assert.equal(md({ kind: "tool-result" }, '{"a":[1,2'), "");
  assert.equal(md({ kind: "tool-result" }, '{"a":1}\n{"a":2}'), "");
  assert.equal(md({ kind: "tool-result" }, "[]"), "```json\n[]\n```");
});

test("a diff is fenced as a diff; other tool output stays exact", () => {
  const diff = "diff --git a/f b/f\n@@ -1,2 +1,2 @@\n-a\n+b\n";
  assert.equal(md({ kind: "tool-result" }, diff), "```diff\n" + diff + "\n```");
  assert.equal(md({ kind: "tool-result" }, "# heading-looking output\n- a\n- b"), "");
});

test("captured backtick fences can't close the block they are shown in", () => {
  const out = md({ kind: "tool-result" }, JSON.stringify({ text: "a ```` b" }));
  assert.ok(out.startsWith("`````json\n") && out.endsWith("\n`````"));
});

test("files on disk go by extension", () => {
  assert.equal(md({ kind: "instructions", onDisk: "/p/CLAUDE.md" }, "# Bram"), "# Bram");
  assert.equal(md({ kind: "instructions", onDisk: "/p/hook.sh" }, "echo hi"), "```bash\necho hi\n```");
  assert.equal(md({ kind: "instructions", onDisk: "/p/notes" }, "# looks like md"), "");
  assert.equal(md({ kind: "image", onDisk: "/p/shot.png", bytes: 9 }, "x"), "");
});

test("encrypted thinking, a shown message and oversized text", () => {
  assert.equal(md({ kind: "thinking", opaqueBytes: 40, bytes: 40 }, ""), "");
  assert.equal(md({ kind: "thinking" }, "**Plan**\n\nDo it."), "**Plan**\n\nDo it.");
  assert.equal(md({ kind: "user", shown: "## Said\n\ntext" }, "pointer"), "## Said\n\ntext");
  assert.equal(md({ kind: "agent" }, "# big\n" + "x".repeat(400001)), "");
});

test("a memory file: Markdown, known source, or plain", () => {
  const f = window.__bramStackFileMarkdown;
  assert.equal(f("MEMORY.md", { content: "- a" }), "- a");
  assert.equal(f("settings.json", { content: "{}" }), "```json\n{}\n```");
  assert.equal(f("notes.txt", { content: "hi" }), "");
  assert.equal(f("MEMORY.md", null), "");
});
