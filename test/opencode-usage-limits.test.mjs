import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

// The pane's limits helpers, as they are in helpers.js.
const helpers = readFileSync(new URL("../app/__shell/helpers.js", import.meta.url), "utf8");
const from = helpers.indexOf("window.__bramLimitsProviders = function");
const to = helpers.indexOf("window.__bramLimitsWindowLine = function");
assert.ok(from >= 0 && to > from);
const names = { opencode: "OpenCode", codex: "Codex", claude: "Claude", antigravity: "Antigravity" };
const window = { __bramProviderKey: p => names[p] ? p : "", __bramLimitsProviderName: p => names[p] || p, __bramIframeTrace() {} };
vm.runInNewContext(helpers.slice(from, to), { window });

const NOW = 1_000_000_000_000;
const HOUR = 3_600_000;
// The reading the host serves for the limit of 2026-12-20.
const free = { resetsAtMs: NOW + HOUR, message: "Free usage limit reached on deepseek-v4.1-flash-free",
  scope: "free", model: "deepseek-v4.1-flash-free", modelProvider: "opencode" };
const codexRoom = { provider: "codex", windows: [{ label: "5-hour", usedPercent: 10, resetsAtMs: NOW + HOUR }] };
const data = limited => ({
  providers: [codexRoom, { provider: "opencode", limited }],
  switchOrder: [{ provider: "codex", reason: "default" }],
});
// The footer's session row: the model as the footer shows it.
const on = model => ({ provider: "opencode", model });
const footer = (limited, session, now = NOW) => window.__bramLimitsFooterText(data(limited), session, now);
const target = (limited, session, now = NOW) => window.__bramLimitsSwitchTarget(data(limited), session, now, {});
const summary = (limited, now = NOW) => window.__bramLimitsProviderSummary({ provider: "opencode", limited }, now);

test("a free model's limit doesn't flag a session on a paid model", () => {
  const paid = on("GPT-6.2-astra");
  assert.equal(footer(free, paid), "· limits");
  assert.equal(target(free, paid), "");
  assert.equal(window.__bramLimitsFooterColor(data(free), paid, NOW, {}), "$textColor-secondary");
});

test("the session on the limited model is flagged, and offered a switch", () => {
  // The footer's spelling of the id the limit names.
  const same = on("Deepseek v4.1.flash.free");
  assert.match(footer(free, same), /^· Free models limited · resets /);
  assert.equal(target(free, same), "codex");
  assert.match(window.__bramLimitsSwitchWhy(data(free), same, NOW), /OpenCode \(Free models\) is limited/);
});

test("the free limit is shared: another free model is limited too", () => {
  assert.match(footer(free, on("Glm 5.free")), /^· Free models limited/);
});

test("one model's own limit covers that model only", () => {
  const own = { resetsAtMs: NOW + HOUR, message: "", scope: "model", model: "gpt-6.2-astra", modelProvider: "openai" };
  assert.match(footer(own, on("GPT-6.2-astra")), /^· gpt-6\.2-astra limited · resets /);
  assert.equal(footer(own, on("Deepseek v4.1.flash.free")), "· limits");
  assert.match(summary(own), /^OpenCode · gpt-6\.2-astra limited · resets /);
});

test("a limit that names no model is reported without saying OpenCode is stopped", () => {
  const unknown = { resetsAtMs: NOW + HOUR, message: "", scope: "unknown" };
  assert.match(footer(unknown, on("GPT-6.2-astra")), /^· last reply hit a limit · resets /);
  assert.match(summary(unknown), /^OpenCode · last reply hit a limit · resets /);
  assert.doesNotMatch(summary(unknown), /OpenCode · limited/);
});

test("with no session model known, the limit is shown for what it covers", () => {
  assert.match(footer(free, { provider: "opencode" }), /^· Free models limited/);
});

test("the dialog names the pool and the model that hit it, and agrees with the footer", () => {
  assert.match(summary(free), /^OpenCode · Free models limited \(hit on deepseek-v4\.1-flash-free\) · resets /);
  const reset = /resets (.+)$/.exec(summary(free))[1];
  assert.ok(footer(free, on("Deepseek v4.1.flash.free")).endsWith("resets " + reset));
});

test("an expired limit clears everywhere", () => {
  const later = NOW + 2 * HOUR;
  assert.equal(footer(free, on("Deepseek v4.1.flash.free"), later), "· limits");
  assert.equal(target(free, on("Deepseek v4.1.flash.free"), later), "");
  assert.equal(summary(free, later), "OpenCode · nothing reported");
});

test("a limit without a scope is still the whole provider's", () => {
  const whole = { provider: "codex", limited: { resetsAtMs: NOW + HOUR, message: "weekly limit used up" } };
  const d = { providers: [whole] };
  assert.match(window.__bramLimitsFooterText(d, { provider: "codex", model: "GPT-6.1" }, NOW), /^· limited · resets /);
  assert.match(window.__bramLimitsProviderSummary(whole, NOW), /^Codex · limited · resets /);
});
