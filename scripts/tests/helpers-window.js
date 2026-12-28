// The stub window the *.test.js files here load app/__shell/helpers.js under.
// It answers anything helpers.js touches at load with an inert value. If a
// later helpers.js needs something real at load, a test fails at the load step
// and names the line; add that one thing to `real` below.
//
// loadHelpers() returns `real`, which holds what helpers.js put on `window`.
//   scripts   files of app/__shell to run, in order
//   document  fields to add to the stub document
//   globals   entries of `real` to add or replace
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");
const shell = path.join(__dirname, "../../app/__shell");

const inert = () =>
  new Proxy(function () {}, {
    get: (t, k) => {
      if (k === Symbol.toPrimitive) return () => "";
      if (k === "then") return undefined;
      if (k === Symbol.iterator) return function* () {};
      if (k === "length") return 0;
      return inert();
    },
    apply: () => inert(),
    construct: () => inert(),
    has: () => true,
  });

module.exports = function loadHelpers({ scripts = ["helpers.js"], document = {}, globals = {} } = {}) {
  const real = {
    console, setTimeout, clearTimeout, setInterval: () => 0, clearInterval: () => {},
    Date, JSON, Math, Object, Array, String, Number, Boolean, RegExp, Error, Promise, Map, Set, WeakMap, Symbol,
    parseInt, parseFloat, isNaN, isFinite, encodeURIComponent, decodeURIComponent, undefined, NaN, Infinity,
    fetch: () => Promise.resolve({ ok: false, status: 0, json: async () => ({}), text: async () => "" }),
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => true,
    parent: { postMessage: () => {} },
    document: new Proxy(
      { activeElement: null, addEventListener: () => {}, currentScript: null, ...document },
      { get: (t, k) => (k in t ? t[k] : inert()) },
    ),
    ...globals,
  };
  const sandbox = new Proxy(real, {
    has: () => true,
    get: (t, k) => {
      if (k === "window" || k === "self" || k === "globalThis" || k === "top") return sandbox;
      if (k in t) return t[k];
      if (typeof k === "symbol") return undefined;
      return inert();
    },
    set: (t, k, v) => {
      t[k] = v;
      return true;
    },
  });
  vm.createContext(sandbox);
  for (const f of scripts) {
    vm.runInContext(fs.readFileSync(path.join(shell, f), "utf8"), sandbox, { filename: f });
  }
  return real;
};
