// judell/bram#386: the target-app preview pane runs inside Bram's app
// bundle, which has no NSLocationWhenInUseUsageDescription, so macOS never
// lets the pane request location -- navigator.geolocation exists but
// getCurrentPosition always fails with PERMISSION_DENIED. That lets a
// well-written app's own feature detection pass and then hit a denial
// nobody can act on. Rather than support a scenario no real user is in
// (real users open the deployed app in a browser, never this pane), make
// geolocation ABSENT here, so "geolocation" in navigator and
// if (navigator.geolocation) both fail honestly and apps take their own
// no-location path. Inserted as the first child of <head> by
// insert_preview_shim() in src-tauri/src/lib.rs so it runs before the
// page's own scripts. Self-contained, no dependencies, and never allowed
// to throw past this file -- a broken preview pane would be worse than a
// present geolocation API.
(function () {
  try {
    if (typeof location === "undefined" || location.protocol !== "bramapp:") {
      return;
    }
    try {
      delete Navigator.prototype.geolocation;
    } catch (e) {
      // Some engines refuse to delete a non-configurable accessor; the
      // "geolocation" in navigator check below decides whether a fallback
      // is still needed.
    }
    if ("geolocation" in navigator) {
      try {
        Object.defineProperty(Navigator.prototype, "geolocation", {
          get: function () {
            return undefined;
          },
          configurable: true,
        });
      } catch (e) {
        // Nothing more we can safely try; leave navigator.geolocation as-is
        // rather than throw and break the page.
      }
    }
    if (typeof console !== "undefined" && console && typeof console.info === "function") {
      console.info(
        "Bram preview: geolocation is not available in this pane. Open the app in a browser to use location."
      );
    }
  } catch (e) {
    // Never break the page over this.
  }
  // preview-shim-hmr-websocket: the pane proxies the project server over
  // plain HTTP through the bramapp: scheme, and a scheme handler carries no
  // websocket. A dev server's HMR client aims its socket at the page's own
  // host (here `localhost` with no port) and fails; Next then reloads the
  // page every 40 seconds (~/cognitive-tours, 2026-12-09). The host puts
  // the project server's origin on this script tag, and a socket aimed at
  // the page's own host is redirected there. Any other address is the
  // app's own choice and passes through. `instanceof WebSocket` and the
  // state constants keep working.
  try {
    var script = typeof document !== "undefined" ? document.currentScript : null;
    var origin = script && script.dataset ? script.dataset.projectOrigin : "";
    var Native = typeof window !== "undefined" ? window.WebSocket : undefined;
    if (origin && typeof Native === "function" && typeof URL === "function") {
      var target = new URL(origin);
      var pageHost = location.host;
      var said = false;
      var redirect = function (url) {
        var u;
        try {
          u = new URL(String(url), location.href);
        } catch (e) {
          return url;
        }
        if ((u.protocol !== "ws:" && u.protocol !== "wss:") || u.host !== pageHost) {
          return url;
        }
        u.protocol = target.protocol === "https:" ? "wss:" : "ws:";
        u.host = target.host;
        if (!said && typeof console !== "undefined" && console && typeof console.info === "function") {
          said = true;
          console.info(
            "Bram preview: a websocket to " + pageHost + " goes to " + target.host + ", the project server."
          );
        }
        return u.toString();
      };
      var Wrapped = function WebSocket(url, protocols) {
        var to = redirect(url);
        return protocols === undefined ? new Native(to) : new Native(to, protocols);
      };
      Wrapped.prototype = Native.prototype;
      ["CONNECTING", "OPEN", "CLOSING", "CLOSED"].forEach(function (k) {
        try {
          Wrapped[k] = Native[k];
        } catch (e) {}
      });
      window.WebSocket = Wrapped;
    }
  } catch (e) {
    // Never break the page over this.
  }
})();
