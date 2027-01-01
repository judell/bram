//! Which requests Bram refuses, and the calls Setup pre-approves for Claude.

use super::{StateHoldObstacle, SHELL_ORIGIN, TARGET_ORIGIN};

pub(crate) const CLAUDE_CURL_ALLOW_PATTERNS: &[&str] = &[
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__worklist*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST \"http://127.0.0.1*__worklist*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST * \"http://127.0.0.1*__worklist*)",
    // The read routes by name, not `__issue*` or `__enhance*`: those name
    // /__issue/comment (a forge post) and /__enhance/run (Setup). The `*`s
    // still match far more (docs/authorization.md, "Claude's pre-approved
    // calls"), so the gate itself refuses a GET on what changes state.
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__issue?number=*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__issues*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__enhance/status*)",
    // The project search every agent is told to make first. All of its routes
    // (/__search, /__search/doc, /__search-index-status) only read.
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__search*)",
    // suggest-fresh-session: the convention reads GET /__settings (the
    // `sessions` switches) and posts to /__sessions/suggest. The POST entries
    // name that one route, not `__sessions*`, so a later POST route under
    // /__sessions is not pre-approved by accident.
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__settings*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST \"http://127.0.0.1*__sessions/suggest*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 -X POST * \"http://127.0.0.1*__sessions/suggest*)",
];

// Broader patterns earlier Setups wrote; the merge takes them out.
pub(crate) const CLAUDE_CURL_RETIRED_ALLOW_PATTERNS: &[&str] = &[
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__issue*)",
    "Bash(curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1 \"http://127.0.0.1*__enhance*)",
];

// issue-465 (docs/security.md H6 send half, M7): the Origin rule for
// state-changing requests. CORS stops a foreign page READING responses; it does
// not stop the request, so a foreign Origin is refused outright. No-Origin
// callers pass (the pane's own fetches, hooks, guards, scripts and curl send
// none; a same-user local process is H6's accepted residual). The shell origin
// passes. `Origin: null` (sandboxed iframes, file:// pages) is foreign. The
// display-only target pane (`bramapp://localhost`) is foreign here too.
// Pure for unit testing.
pub(crate) fn state_change_origin_allowed(request_origin: Option<&str>) -> bool {
    match request_origin {
        None => true,
        Some(o) => o == SHELL_ORIGIN,
    }
}

// GET routes that change state or have side effects beyond reading. Origin
// rule applies to them as to non-GET methods. Keep in step with route_request.
const STATE_CHANGING_GET_PATHS: &[&str] = &[
    "__issue/comment",    // forge write
    "__enhance/run",      // runs Setup (writes files, hooks)
    "__restart-server",   // restarts the spawned project server
    "__worklist/resolve", // consumes the recorded approval
    "__startup-ready",    // emits startup events
    "__sessions/delete",  // removes a transcript
    "__sessions/rename",
    "__sessions/pair", // writes the pair record, as unpair does
    "__sessions/unpair",
];

// The two on that list a GET may still call. The rest answer only to POST: an
// approved read is a GET with a wildcard in its address, so any GET route can
// be reached by a command that mentions an approved word.
const STATE_CHANGING_GET_ALLOWED: &[&str] = &[
    "__worklist/resolve", // the agents' own call, approved on purpose
    "__startup-ready",    // only repeats an event to the pane
];

// POST routes that cannot change state because the engine enforces read-only
// (for `query`: read-only open plus `PRAGMA query_only`, #355), so a project
// page's own loopback origin may call them. Hand-kept like its sibling above.
const READ_ONLY_POST_PATHS: &[&str] = &["query"];

// doorway-stage-a-repo-prompt: POST routes a page this Bram serves may call
// from its own loopback origin (http://127.0.0.1:<port> or
// http://localhost:<port>, this port only). Not a same-origin allowance in
// general: each route here must be safe for any such page to call. The
// doorway is: a request can only NAME a prompt the repo declared in
// committed `.bram.json`, and the text is staged in the message box, never
// sent. Hand-kept like its siblings above.
//
// pane-doorway-stage: the target pane's origin (TARGET_ORIGIN) counts as a
// page this Bram serves too, so an app shown inside Bram's window can do
// what the same app in a browser tab already can. Any app, any provider:
// nothing here names one. The pane's scheme handler passes these paths, and
// only these, through to the loopback (handle_target_scheme).
//
// doorway-say-in-assistant-voice: `say` is safe on the same terms: a page
// can only NAME a message the repo declared, and it is shown, never sent;
// it reaches the agent only as a note on a message the user chose to send.
const PAGE_ORIGIN_POST_PATHS: &[&str] = &["__doorway/stage", "__doorway/say"];

fn page_origin_allowed(request_origin: Option<&str>, port: Option<u16>) -> bool {
    let (Some(origin), Some(port)) = (request_origin, port) else {
        return false;
    };
    let origin = origin.trim().to_ascii_lowercase();
    origin == format!("http://127.0.0.1:{port}")
        || origin == format!("http://localhost:{port}")
        || origin == TARGET_ORIGIN
}

// pane-doorway-stage: whether the target pane's scheme handler passes this
// request through to the loopback rather than refusing it. POST only, and
// only the page-origin routes the loopback gate admits from a page.
pub(crate) fn target_scheme_passes_page_post(method: &str, rel: &str) -> bool {
    method == "POST" && PAGE_ORIGIN_POST_PATHS.contains(&rel)
}

// issue-469-retire-resources step 2: the routes that may still change
// something while the start is held. None of them writes Bram's state: the
// banner's button (migrate-relaunch), a self-update (a newer Bram is a way
// out), the pane's trace (off under a hold), and the startup-ready signal.
const HELD_ALLOWED_PATHS: &[&str] = &[
    "__state-dir/migrate-relaunch",
    "__self-update",
    "__self-update/relaunch",
    "__trace/pane",
    "__startup-ready",
];

// The loopback gate's hold half, pure: Some(obstacle) when a request that
// changes state (request_changes_state) arrives while `obstacle` holds and
// isn't one of HELD_ALLOWED_PATHS. Every route added later is refused by
// default.
pub(crate) fn held_write_refusal(
    method: &str,
    path: &str,
    obstacle: Option<StateHoldObstacle>,
) -> Option<StateHoldObstacle> {
    let obstacle = obstacle?;
    (request_changes_state(method, path) && !HELD_ALLOWED_PATHS.contains(&path)).then_some(obstacle)
}

fn request_changes_state(method: &str, path: &str) -> bool {
    if method == "POST" && READ_ONLY_POST_PATHS.contains(&path) {
        return false;
    }
    !matches!(method, "GET" | "HEAD" | "OPTIONS") || STATE_CHANGING_GET_PATHS.contains(&path)
}

// Host must be 127.0.0.1 or localhost at this instance's port; anything else
// is a DNS-rebinding attempt. A missing Host passes: HTTP/1.1 requires one, so
// only a hand-rolled HTTP/1.0 client omits it, and a browser (the rebinding
// vector) always sends it. Pure for unit testing.
fn loopback_host_allowed(host: Option<&str>, port: Option<u16>) -> bool {
    let Some(host) = host else { return true };
    let Some(port) = port else { return true };
    let host = host.trim().to_ascii_lowercase();
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

// Why the gate refused a request. A new reason needs its own code and
// sentence here before it compiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GateRefusal {
    BadHost,
    ForeignOrigin,
    PostOnly,
}

impl GateRefusal {
    // The code the trace records.
    pub(crate) fn code(self) -> &'static str {
        match self {
            GateRefusal::BadHost => "bad-host",
            GateRefusal::ForeignOrigin => "foreign-origin",
            GateRefusal::PostOnly => "post-only",
        }
    }

    // What the refused caller is told.
    pub(crate) fn message(self) -> &'static str {
        match self {
            GateRefusal::BadHost => "forbidden: this host isn't accepted",
            GateRefusal::ForeignOrigin => "forbidden: cross-origin caller",
            GateRefusal::PostOnly => "forbidden: this address answers only to POST",
        }
    }
}

// The gate: Some(reason) when the request must be refused with 403.
pub(crate) fn loopback_gate_refusal(
    method: &str,
    path: &str,
    request_origin: Option<&str>,
    request_host: Option<&str>,
    port: Option<u16>,
) -> Option<GateRefusal> {
    if !loopback_host_allowed(request_host, port) {
        return Some(GateRefusal::BadHost);
    }
    if request_changes_state(method, path)
        && !state_change_origin_allowed(request_origin)
        && !(method == "POST"
            && PAGE_ORIGIN_POST_PATHS.contains(&path)
            && page_origin_allowed(request_origin, port))
    {
        return Some(GateRefusal::ForeignOrigin);
    }
    // route_request ignores the method, so the refusal has to be here.
    if method != "POST"
        && STATE_CHANGING_GET_PATHS.contains(&path)
        && !STATE_CHANGING_GET_ALLOWED.contains(&path)
    {
        return Some(GateRefusal::PostOnly);
    }
    None
}

#[cfg(test)]
mod curl_allowlist_tests {
    use super::{
        loopback_gate_refusal, GateRefusal, CLAUDE_CURL_ALLOW_PATTERNS, STATE_CHANGING_GET_PATHS,
    };
    use crate::guard_shadow_registration_tests::temp_settings;
    use crate::merge_claude_curl_allowlist_into_settings;

    const CURL: &str = "curl -4 -sS --retry-connrefused --retry 3 --retry-delay 1";

    // `*` matches any characters, as in Claude Code's Bash permission patterns.
    fn matches(pattern: &str, text: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == text,
            Some((head, rest)) => text.strip_prefix(head).map_or(false, |t| {
                (0..=t.len())
                    .filter(|i| t.is_char_boundary(*i))
                    .any(|i| matches(rest, &t[i..]))
            }),
        }
    }

    // The wildcard before the approved word lets any address through a GET
    // pattern by carrying the word in its query, so the gate has to refuse it.
    #[test]
    fn no_approved_get_pattern_reaches_a_state_change() {
        let mut tried = 0;
        for pattern in CLAUDE_CURL_ALLOW_PATTERNS {
            if pattern.contains("-X POST") {
                continue;
            }
            let word = pattern
                .split_once("127.0.0.1*")
                .and_then(|(_, rest)| rest.strip_suffix("*)"))
                .expect(pattern);
            for route in [
                "__issue/comment",
                "__enhance/run",
                "__restart-server",
                "__sessions/delete",
                "__sessions/rename",
                "__sessions/pair",
                "__sessions/unpair",
            ] {
                for slashes in ["/", "//"] {
                    let target = format!("{slashes}{route}?x={word}");
                    let command = format!("Bash({CURL} \"http://127.0.0.1:61455{target}\")");
                    assert!(matches(pattern, &command), "{command}");
                    // The path as handle_http takes it from the request.
                    let path = target.split('?').next().unwrap().trim_start_matches('/');
                    for method in ["GET", "HEAD"] {
                        assert_eq!(
                            loopback_gate_refusal(method, path, None, None, None),
                            Some(GateRefusal::PostOnly),
                            "{method} {command}"
                        );
                    }
                    tried += 1;
                }
            }
        }
        assert!(tried > 0);
    }

    // Setup's allowlist approves the issue and Setup-status reads, not the
    // forge post or the Setup run beside them, and takes out the broad
    // entries an earlier Setup wrote without touching the user's own.
    #[test]
    fn the_curl_allowlist_leaves_out_state_changing_gets() {
        let broad =
            ["__issue*", "__enhance*"].map(|r| format!("Bash({CURL} \"http://127.0.0.1*{r})"));
        let path = temp_settings("curl-allow", None);
        let body = serde_json::json!({
            "permissions": { "allow": [broad[0], "Bash(make test)", broad[1]] }
        });
        std::fs::write(&path, body.to_string()).unwrap();
        assert!(merge_claude_curl_allowlist_into_settings(&path).unwrap());
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let allow: Vec<&str> = v["permissions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e.as_str())
            .collect();
        assert!(allow.contains(&"Bash(make test)"));
        let allowed = |route: &str| {
            let command = format!("Bash({CURL} \"http://127.0.0.1:61455/{route}\")");
            allow.iter().any(|p| matches(p, &command))
        };
        // Resolving a recorded click is the agent's own call.
        let own = "__worklist/resolve";
        for route in STATE_CHANGING_GET_PATHS.iter().filter(|r| **r != own) {
            assert!(!allowed(&format!("{route}?number=5&body=hi")), "{route}");
        }
        assert!(!allowed("__issue-close-queue/withdraw"));
        for route in [
            "__issue?number=5",
            "__issues?limit=20",
            "__enhance/status",
            "__search?q=spinner&limit=20",
            "__search/doc?id=5",
            "__search-index-status",
            "__worklist/resolve",
        ] {
            assert!(allowed(route), "{route}");
        }
        assert!(!merge_claude_curl_allowlist_into_settings(&path).unwrap());
    }
}

#[cfg(test)]
mod held_write_tests {
    // The loopback half of the hold: every state-changing route is refused
    // with the obstacle, except the hold's own way out and pane plumbing that
    // writes no state; reads pass.
    #[test]
    fn held_write_refusal_refuses_state_writes_only() {
        use super::{held_write_refusal, StateHoldObstacle, HELD_ALLOWED_PATHS};
        let held = Some(StateHoldObstacle::ForeignDotBram);
        for path in [
            "__worklist/mutate",
            "__worklist/commit",
            "__worklist/drop",
            "__worklist/end",
            "__worklist/reorder",
            "__worklist/plan",
            "__queue/save",
            "__draft/save",
            "__settings",
            "__agent/session",
            "__needs-you/dismiss",
            "__paste-image",
            "__test/switch",
            "__anything-added-later",
        ] {
            assert_eq!(held_write_refusal("POST", path, held), held, "{path}");
            assert_eq!(held_write_refusal("POST", path, None), None, "{path}");
        }
        for path in ["__worklist/resolve", "__enhance/run", "__sessions/delete"] {
            assert_eq!(held_write_refusal("GET", path, held), held, "{path}");
        }
        for path in HELD_ALLOWED_PATHS {
            assert_eq!(held_write_refusal("POST", path, held), None, "{path}");
        }
        for path in ["__worklist", "__enhance/status", "__bram/worklist.json"] {
            assert_eq!(held_write_refusal("GET", path, held), None, "{path}");
        }
        assert_eq!(held_write_refusal("POST", "query", held), None);
    }
}

#[cfg(test)]
mod cors_origin_tests {
    use super::{
        loopback_gate_refusal, loopback_host_allowed, state_change_origin_allowed,
        target_scheme_passes_page_post, GateRefusal,
    };
    use crate::{SHELL_ORIGIN, TARGET_ORIGIN};

    #[test]
    fn each_refusal_reason_has_its_own_sentence_and_code() {
        let all = [
            GateRefusal::BadHost,
            GateRefusal::ForeignOrigin,
            GateRefusal::PostOnly,
        ];
        let sentences: std::collections::HashSet<&str> = all.iter().map(|r| r.message()).collect();
        assert_eq!(sentences.len(), 3);
        // The text callers have seen all along, and the codes the trace has used.
        assert_eq!(
            GateRefusal::ForeignOrigin.message(),
            "forbidden: cross-origin caller"
        );
        assert_eq!(
            all.map(GateRefusal::code),
            ["bad-host", "foreign-origin", "post-only"]
        );
    }

    #[test]
    fn state_change_rule_passes_no_origin_and_shell_only() {
        assert!(state_change_origin_allowed(None));
        assert!(state_change_origin_allowed(Some(SHELL_ORIGIN)));
        assert!(!state_change_origin_allowed(Some("https://evil.example")));
        assert!(!state_change_origin_allowed(Some("bramapp://localhost")));
        assert!(!state_change_origin_allowed(Some(
            "http://bramapp.localhost"
        )));
        assert!(!state_change_origin_allowed(Some("null")));
        assert!(!state_change_origin_allowed(Some("")));
    }

    #[test]
    fn host_must_be_loopback_at_our_port() {
        let p = Some(5000u16);
        assert!(loopback_host_allowed(Some("127.0.0.1:5000"), p));
        assert!(loopback_host_allowed(Some("localhost:5000"), p));
        assert!(loopback_host_allowed(Some("LocalHost:5000"), p));
        assert!(loopback_host_allowed(None, p));
        assert!(!loopback_host_allowed(Some("127.0.0.1:5001"), p));
        assert!(!loopback_host_allowed(Some("127.0.0.1"), p));
        assert!(!loopback_host_allowed(Some("evil.example:5000"), p));
        assert!(!loopback_host_allowed(
            Some("127.0.0.1.evil.example:5000"),
            p
        ));
        assert!(!loopback_host_allowed(Some(""), p));
    }

    // A GET that changes state is one an approved read can be shaped into, so
    // these answer only to POST, whoever asks.
    #[test]
    fn state_changing_addresses_answer_only_to_post() {
        let h = Some("127.0.0.1:5000");
        let p = Some(5000u16);
        for path in [
            "__issue/comment",
            "__enhance/run",
            "__restart-server",
            "__sessions/delete",
            "__sessions/rename",
            "__sessions/pair",
            "__sessions/unpair",
        ] {
            for origin in [None, Some(SHELL_ORIGIN)] {
                for method in ["GET", "HEAD", "OPTIONS", "PUT", "DELETE"] {
                    assert_eq!(
                        loopback_gate_refusal(method, path, origin, h, p),
                        Some(GateRefusal::PostOnly),
                        "{method} {path}"
                    );
                }
                assert_eq!(
                    loopback_gate_refusal("POST", path, origin, h, p),
                    None,
                    "{path}"
                );
            }
            // POST opens nothing to a page or to the target pane.
            for other in [
                "https://evil.example",
                "http://127.0.0.1:5000",
                TARGET_ORIGIN,
                "null",
            ] {
                assert_eq!(
                    loopback_gate_refusal("POST", path, Some(other), h, p),
                    Some(GateRefusal::ForeignOrigin),
                    "{other} {path}"
                );
            }
            assert!(!target_scheme_passes_page_post("POST", path), "{path}");
        }
        // The two that stay GET: the agents' approval read and the startup signal.
        for path in ["__worklist/resolve", "__startup-ready"] {
            assert_eq!(loopback_gate_refusal("GET", path, None, h, p), None);
        }
    }

    #[test]
    fn gate_refuses_foreign_origin_on_state_changes_only() {
        let h = Some("127.0.0.1:5000");
        let p = Some(5000u16);
        let evil = Some("https://evil.example");
        // state-changing: POST, and the GET routes with side effects
        assert_eq!(
            loopback_gate_refusal("POST", "__worklist/reorder", evil, h, p),
            Some(GateRefusal::ForeignOrigin)
        );
        assert_eq!(
            loopback_gate_refusal(
                "POST",
                "__worklist/reorder",
                Some("bramapp://localhost"),
                h,
                p
            ),
            Some(GateRefusal::ForeignOrigin)
        );
        assert_eq!(
            loopback_gate_refusal("GET", "__enhance/run", evil, h, p),
            Some(GateRefusal::ForeignOrigin)
        );
        assert_eq!(
            loopback_gate_refusal("GET", "__issue/comment", evil, h, p),
            Some(GateRefusal::ForeignOrigin)
        );
        for path in [
            "__sessions/delete",
            "__sessions/rename",
            "__sessions/pair",
            "__sessions/unpair",
        ] {
            assert_eq!(
                loopback_gate_refusal("GET", path, evil, h, p),
                Some(GateRefusal::ForeignOrigin),
                "{path}"
            );
            // The pane's own fetch sends no Origin.
            assert_eq!(loopback_gate_refusal("POST", path, None, h, p), None);
        }
        assert_eq!(
            loopback_gate_refusal("POST", "__self-update", evil, h, p),
            Some(GateRefusal::ForeignOrigin)
        );
        // read-only POST: a page's own loopback origin may call /query
        assert_eq!(
            loopback_gate_refusal("POST", "query", Some("http://127.0.0.1:57373"), h, p),
            None
        );
        assert_eq!(
            loopback_gate_refusal("POST", "query", Some("bramapp://localhost"), h, p),
            None
        );
        assert_eq!(
            loopback_gate_refusal(
                "POST",
                "query",
                Some("http://127.0.0.1:57373"),
                Some("evil.example:5000"),
                p
            ),
            Some(GateRefusal::BadHost)
        );
        assert_eq!(
            loopback_gate_refusal(
                "POST",
                "__worklist/reorder",
                Some("http://127.0.0.1:57373"),
                h,
                p
            ),
            Some(GateRefusal::ForeignOrigin)
        );
        assert_eq!(
            loopback_gate_refusal("GET", "__enhance/run", Some("http://127.0.0.1:57373"), h, p),
            Some(GateRefusal::ForeignOrigin)
        );
        // doorway-stage-a-repo-prompt: the doorway accepts this Bram's own
        // page origin, at this port only; nothing else widens.
        // pane-doorway-stage: and the target pane's own origin, so an app
        // inside Bram's window can do what it can in a browser tab.
        for own in [
            "http://127.0.0.1:5000",
            "http://localhost:5000",
            TARGET_ORIGIN,
        ] {
            assert_eq!(
                loopback_gate_refusal("POST", "__doorway/stage", Some(own), h, p),
                None,
                "{own}"
            );
        }
        // The other platform's spelling of the pane origin is not this
        // platform's pane.
        let other_pane = if TARGET_ORIGIN == "bramapp://localhost" {
            "http://bramapp.localhost"
        } else {
            "bramapp://localhost"
        };
        for other in [
            "http://127.0.0.1:5001",
            "http://localhost:57373",
            "https://127.0.0.1:5000",
            "https://evil.example",
            other_pane,
            "bramapp://localhost:5000",
            "bramapp://evil",
            "null",
            "",
        ] {
            assert_eq!(
                loopback_gate_refusal("POST", "__doorway/stage", Some(other), h, p),
                Some(GateRefusal::ForeignOrigin),
                "{other}"
            );
        }
        assert_eq!(
            loopback_gate_refusal(
                "POST",
                "__worklist/reorder",
                Some("http://127.0.0.1:5000"),
                h,
                p
            ),
            Some(GateRefusal::ForeignOrigin),
            "the page origin opens only the doorway"
        );
        for route in ["__worklist/reorder", "__worklist/mutate", "__self-update"] {
            assert_eq!(
                loopback_gate_refusal("POST", route, Some(TARGET_ORIGIN), h, p),
                Some(GateRefusal::ForeignOrigin),
                "the pane origin opens only the doorway: {route}"
            );
        }
        // pane-doorway-stage: the pane's scheme handler passes only a POST
        // to a page-origin route; every other host route stays refused.
        assert!(target_scheme_passes_page_post("POST", "__doorway/stage"));
        assert!(target_scheme_passes_page_post("POST", "__doorway/say"));
        for own in ["http://127.0.0.1:5000", TARGET_ORIGIN] {
            assert_eq!(
                loopback_gate_refusal("POST", "__doorway/say", Some(own), h, p),
                None,
                "{own}"
            );
        }
        assert_eq!(
            loopback_gate_refusal("POST", "__doorway/say", Some("https://evil.example"), h, p),
            Some(GateRefusal::ForeignOrigin)
        );
        for (method, rel) in [
            ("GET", "__doorway/stage"),
            ("GET", "__doorway/say"),
            ("POST", "__doorway/say/x"),
            ("POST", "__doorway/stage/x"),
            ("POST", "__settings"),
            ("POST", "__worklist/mutate"),
            ("POST", "__worklist/commit"),
            ("GET", "__file"),
            ("POST", "query"),
        ] {
            assert!(
                !target_scheme_passes_page_post(method, rel),
                "{method} {rel}"
            );
        }
        assert_eq!(
            loopback_gate_refusal("POST", "__doorway/stage", None, h, p),
            None
        );
        // legitimate
        assert_eq!(
            loopback_gate_refusal("POST", "__worklist/reorder", None, h, p),
            None
        );
        assert_eq!(
            loopback_gate_refusal("POST", "__worklist/reorder", Some(SHELL_ORIGIN), h, p),
            None
        );
        // reads from a foreign origin still reach the handler (CORS governs reading)
        assert_eq!(loopback_gate_refusal("GET", "__worklist", evil, h, p), None);
        assert_eq!(
            loopback_gate_refusal("OPTIONS", "__worklist", evil, h, p),
            None
        );
        // bad Host refused even for a read
        assert_eq!(
            loopback_gate_refusal("GET", "__worklist", None, Some("evil.example:5000"), p),
            Some(GateRefusal::BadHost)
        );
    }
}
