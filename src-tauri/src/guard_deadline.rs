// A deadline inside the worklist guard. Claude, Codex and Antigravity (1.5.25
// and later) all run the tool call when the hook is killed at its timeout
// (measured: docs/agent-specimens/<agent>/hooks/failure-posture/posture.md), so
// a hung guard must answer deny itself, before the CLI gives up. OpenCode needs
// none: its plugin kills a guard that takes 15 s and denies the call. The menu
// hooks get none either; they never decide a call.
//
// Routing: `run_guard_mode` can forward to the project's own guard, a child
// that inherits our stdout. The deadline travels to that child in an env var
// as an absolute time, and the child answers a little before the parent, so
// the parent sees the child exit and returns its code: one decision, and no
// child left holding the CLI's pipe. A child older than this file has no deadline
// and could still print after the parent's deny; that case isn't covered.

use serde::Serialize;
use std::io::Write;
use std::time::Duration;

/// How long the guard may take before it answers deny itself. Must stay under
/// the hook timeouts Setup registers in lib.rs: agy's
/// (`ANTIGRAVITY_GUARD_TIMEOUT_SECS`) and Codex's, both 10 s. Claude's entry
/// sets none, and its default hasn't been measured.
pub const DEADLINE_SECS: u64 = 8;
/// A routed child answers this much before its parent's deadline.
const CHILD_MARGIN: Duration = Duration::from_millis(500);
const DEADLINE_ENV: &str = "BRAM_GUARD_DEADLINE_EPOCH_MS";

/// The deny the agent reads when the guard ran out of time.
pub const DEADLINE_DENY_REASON: &str = "Blocked: the Bram worklist guard did not answer in time. Retry the call; if it keeps happening, relaunch Bram.";

#[derive(Serialize)]
struct Deny<'a> {
    decision: &'a str,
    reason: &'a str,
}

/// agy's deny (also the Windows fallback file's content, lib.rs).
/// One JSON line, newline included, so it goes out in a single write.
pub fn deny_line(reason: &str) -> String {
    let mut line = serde_json::to_string(&Deny {
        decision: "deny",
        reason,
    })
    .unwrap_or_default();
    line.push('\n');
    line
}

/// A routed child's wait: the parent's deadline less the margin, when the
/// inherited time is plausible (in the future, within one full deadline).
fn child_wait(inherited_ms: Option<i64>, now_ms: i64) -> Option<Duration> {
    let at = inherited_ms?;
    let full = Duration::from_secs(DEADLINE_SECS).as_millis() as i64;
    (at > now_ms && at - now_ms <= full)
        .then(|| Duration::from_millis((at - now_ms) as u64).saturating_sub(CHILD_MARGIN))
}

/// What to print, whether on stderr, and the exit code: the deny each CLI
/// honors, as `answer_deny` (guard.rs) gives it. None for a hook with no
/// deadline.
fn answer(hook: &str) -> Option<(String, bool, i32)> {
    match hook {
        "antigravity-worklist" => Some((deny_line(DEADLINE_DENY_REASON), false, 0)),
        "codex-worklist" => {
            let deny = crate::guard::codex_deny_json(DEADLINE_DENY_REASON);
            Some((format!("{deny}\n"), false, 0))
        }
        "claude-worklist" => Some((format!("{DEADLINE_DENY_REASON}\n"), true, 2)),
        _ => None,
    }
}

/// Called by both entry points before `run_guard_mode`. On expiry it prints the
/// hook's deny and exits.
pub fn start(args: &[String]) {
    let Some((text, on_stderr, code)) = args.first().and_then(|hook| answer(hook)) else {
        return;
    };
    let now = crate::unix_now_ms();
    let inherited = std::env::var(DEADLINE_ENV)
        .ok()
        .and_then(|v| v.parse::<i64>().ok());
    let wait = child_wait(inherited, now).unwrap_or_else(|| {
        // The outermost deadline: hand its time to a routed child.
        let full = Duration::from_secs(DEADLINE_SECS);
        std::env::set_var(DEADLINE_ENV, (now + full.as_millis() as i64).to_string());
        full
    });
    let exit = move || std::process::exit(code);
    if on_stderr {
        watch(wait, text, std::io::stderr(), exit);
    } else {
        watch(wait, text, std::io::stdout(), exit);
    }
}

/// Spawns the watchdog: after `wait` writes the deny to `out` in one write,
/// flushes, and calls `exit`. The process ending ends it.
fn watch<W, E>(wait: Duration, text: String, mut out: W, exit: E)
where
    W: Write + Send + 'static,
    E: FnOnce() + Send + 'static,
{
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
        exit();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<Vec<u8>>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().push(b.to_vec());
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn deadline_prints_one_deny_in_one_write_then_exits() {
        let sink = Sink::default();
        let (done_tx, done) = channel::<()>();
        let (text, _, _) = answer("antigravity-worklist").unwrap();
        watch(Duration::from_millis(30), text, sink.clone(), move || {
            done_tx.send(()).unwrap()
        });
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        let writes = sink.0.lock().unwrap();
        assert_eq!(writes.len(), 1, "the whole line goes out in one write");
        let line = String::from_utf8(writes[0].clone()).unwrap();
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["decision"], "deny");
        assert!(v["reason"].as_str().unwrap().contains("did not answer"));
    }

    // The two shapes the posture specimens show each CLI honoring.
    #[test]
    fn each_cli_gets_a_deny_it_honors() {
        let (text, on_stderr, code) = answer("codex-worklist").unwrap();
        let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!((on_stderr, code), (false, 0));
        let (text, on_stderr, code) = answer("claude-worklist").unwrap();
        assert!(text.contains("did not answer"));
        assert_eq!((on_stderr, code), (true, 2));
        for hook in [
            "opencode-worklist",
            "claude-permission-menu",
            "opencode-after",
        ] {
            assert!(answer(hook).is_none(), "{hook}");
        }
    }

    #[test]
    fn routed_child_answers_before_its_parent() {
        assert_eq!(child_wait(None, 1_000), None);
        // Parent's deadline 6 s away: the child waits 6 s less the margin.
        assert_eq!(
            child_wait(Some(7_000), 1_000),
            Some(Duration::from_secs(6) - CHILD_MARGIN)
        );
        // Stale or absurd values are ignored.
        assert_eq!(child_wait(Some(500), 1_000), None);
        assert_eq!(child_wait(Some(1_000 + 60_000), 1_000), None);
    }

    #[test]
    fn deadline_leaves_room_before_agys_timeout() {
        assert!(DEADLINE_SECS < crate::ANTIGRAVITY_GUARD_TIMEOUT_SECS);
    }
}
