// Local-file links in agent text survive the Markdown renderer's URL rule
// (file-url-links-open-in-transcript).
// Run: node scripts/tests/link-targets.test.js
// Runs the REAL __bramLinkTargetsForRender and __bramLocalLinkRequestFromHref
// from app/__shell/helpers.js. Both are pure, so they load on their own.
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert");
const src = fs.readFileSync(path.join(__dirname, "../../app/__shell/helpers.js"), "utf8");

const window = {};
for (const name of ["__bramLinkTargetsForRender", "__bramLocalLinkRequestFromHref"]) {
  const start = src.indexOf("window." + name + " = function");
  assert.ok(start >= 0, name + " not found in helpers.js");
  new Function("window", src.slice(start, src.indexOf("\n};", start) + 3))(window);
}
const render = window.__bramLinkTargetsForRender;

// [target as written, target rendered, path opened, line]
const cases = [
  ["file:///Users/j/x.md", "/Users/j/x.md", "/Users/j/x.md", null],
  ["file://localhost/Users/j/x.md", "/Users/j/x.md", "/Users/j/x.md", null],
  ["file:///Users/j/x.xmlui#L80", "/Users/j/x.xmlui:80", "/Users/j/x.xmlui", 80],
  ["file:///Users/j/x.xmlui#L80-L98", "/Users/j/x.xmlui:80", "/Users/j/x.xmlui", 80],
  ["file:///Users/j/a%20b.md", "/Users/j/a%20b.md", "/Users/j/a b.md", null],
  ["file:///C:/Users/j/x.md#L7", "/C:/Users/j/x.md:7", "/C:/Users/j/x.md", 7],
  ["C:\\Users\\j\\x.md", "/C:/Users/j/x.md", "/C:/Users/j/x.md", null],
];
for (const [written, rendered, opened, line] of cases) {
  assert.equal(render("see [x](" + written + ") ok"), "see [x](" + rendered + ") ok");
  // The renderer hands a local target to the click handler as a hash route.
  const request = window.__bramLocalLinkRequestFromHref("#" + rendered);
  assert.equal(request.path, opened, written);
  assert.equal(request.line, line, written);
}

// Two links on one line both change.
assert.equal(render("[a](file:///a.md) [b](file:///b.md#L2)"), "[a](/a.md) [b](/b.md:2)");

// Web links, plain paths and fenced code are left alone.
for (const same of [
  "[x](https://example.com/file)",
  "[x](/Users/j/x.md)",
  "```\n[x](file:///Users/j/x.md)\n```",
]) {
  assert.equal(render(same), same);
}

console.log("link-targets: ok");
