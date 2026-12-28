// The orientation site's citation links, on the REAL engine files.
// Run: node scripts/tests/orientation-cite.test.js
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const root = path.join(__dirname, "../..");
const load = (file, edit = (s) => s) => {
  const src = edit(fs.readFileSync(path.join(root, file), "utf8"));
  const win = { location: { pathname: "/", hash: "", search: "" }, addEventListener() {} };
  const document = { addEventListener() {}, querySelector: () => null, documentElement: {} };
  vm.runInNewContext(src, Object.assign(win, { window: win, document, console, fetch: () => new Promise(() => {}), setTimeout }));
  return win.Arch;
};
const specOf = (md) => decodeURIComponent(/\?cite=([^)]*)/.exec(md)[1]);

const Arch = load("orientation/arch.js");
const pin = Arch.site.commitFull;
const other = "f5f4078303b5f5f4078303b5f5f4078303b5aaaa";
const link = (repo, sha) => `[x](https://github.com/${repo}/blob/${sha}/src/a.rs?plain=1#L10-L20)`;

// At the site's pin: as before.
let spec = specOf(Arch.pageLinks(link("judell/bram", pin)));
assert.strictEqual(spec, "src/a.rs:10-20");
assert.strictEqual(Arch.cite(spec).label, "src/a.rs:10-20");
assert.ok(Arch.cite(spec).raw.endsWith(`/judell/bram/${pin}/src/a.rs`));
// At another commit: the dialog reads that commit and says which.
spec = specOf(Arch.pageLinks(link("judell/bram", other)));
assert.ok(Arch.cite(spec).raw.endsWith(`/judell/bram/${other}/src/a.rs`));
assert.ok(Arch.cite(spec).link.includes(`/blob/${other}/src/a.rs?plain=1#L10-L20`));
assert.strictEqual(Arch.cite(spec).label, "src/a.rs:10-20 at f5f40783");
assert.strictEqual(Arch.citeExcerpt("a\nb", spec), "*Line 10 is past the end of src/a.rs (2 lines) at the cited commit.*");
// In another repo: left on the forge.
assert.ok(!Arch.pageLinks(link("someone/else", other)).includes("?cite="));

// A # line inside a code fence doesn't end a section.
const doc = "# Top\n## A\none\n```text\n# Before\n```\ntwo\n## B\nthree\n";
assert.strictEqual(Arch.section(doc, "A", "d.md"), "## A\n\none\n```text\n# Before\n```\ntwo");

// "Open on GitHub" lands on the heading: each space is a hyphen.
assert.strictEqual(Arch.anchorOf("Lifecycle: propose → triage → mechanical transitions"),
  "lifecycle-propose--triage--mechanical-transitions");
assert.strictEqual(Arch.anchorOf("`snake_case` über"), "snake_case-über");

// A failed fetch says so, and the citation dialog's link has the forge's shape.
assert.ok(Arch.citeExcerpt(undefined, spec).startsWith("`src/a.rs` couldn't be read here."));
assert.ok(Arch.section(undefined, "A", "d.md").startsWith("`d.md` couldn't be read here."));
const lab = load("orientation/arch.js", (s) => s.replace('repo: "judell/bram"', 'repo: "g/r", forgeHost: "gitlab.com"'));
assert.ok(lab.cite("src/a.rs:10-20").link.startsWith("https://gitlab.com/g/r/-/blob/"));
assert.ok(lab.cite("src/a.rs:10-20").link.endsWith("/src/a.rs?plain=1#L10-20"));

// The dialogs fetch text: XMLUI would hand over a cited .json file parsed.
for (const dir of ["orientation", "app/__shell/reference/orientation-template"]) {
  const markup = fs.readFileSync(path.join(root, dir, "Main.xmlui"), "utf8");
  for (const id of ["citeDoc", "readerDoc"]) assert.ok(markup.includes(`<DataSource id="${id}" dataType="text"`), id);
}

// The site is a copy of the template: same engine below the SITE block.
const engine = (f) => fs.readFileSync(path.join(root, f), "utf8").split("// ---- Reading the real doc")[1];
assert.strictEqual(engine("orientation/arch.js"), engine("app/__shell/reference/orientation-template/arch.js"));
console.log("orientation-cite: passed");
