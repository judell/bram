// A deadline inside the Antigravity guard. agy 1.5.25 and later run the tool
// call when their hook is killed at its timeout (measured on 1.6.1, see
// docs/agent-specimens/antigravity/hooks/failure-posture/posture.md), so a
// hung guard must answer deny itself, before agy gives up.
//
// Routing: `run_guard_mode` can forward to the project's own guard, a child
// that inherits our stdout. The deadline travels to that child in an env var
// as an absolute time, and the child answers a little before the parent, so
// the parent sees the child exit and returns its code: one decision, and no
// child left holding agy's pipe. A child older than this file has no deadline
// and could still print after the parent's deny; that case isn't covered.

use serde::Serialize;
use std::io::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long the guard may take before it answers deny itself. Must stay under
/// agy's hook timeout (`ANTIGRAVITY_GUARD_TIMEOUT_SECS`, lib.rs; pinned there).
pub const ANTIGRAVITY_DEADLINE_SECS: u64 = 8;
/// A routed child answers this much before its parent's deadline.
const CHILD_MARGIN: Duration = Duration::from_millis(500);
const DEADLINE_ENV: &str = "BRAM_GUARD_DEADLINE_EPOCH_MS";
const HOOK: &str = "antigravity-worklist";

/// The deny agy reads when the guard ran out of time (also the Windows
/// fallback file's content, lib.rs).
pub const DEADLINE_DENY_REASON: &str = "Blocked: the Bram worklist guard did not answer in time. Retry the call; if it keeps happening, relaunch Bram.";

#[derive(Serialize)]
struct Deny<'a> {
    decision: &'a str,
    reason: &'a str,
}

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

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// A routed child's wait: the parent's deadline less the margin, when the
/// inherited time is plausible (in the future, within one full deadline).
fn child_wait(inherited_ms: Option<u128>, now_ms: u128) -> Option<Duration> {
    let at = inherited_ms?;
    let full = Duration::from_secs(ANTIGRAVITY_DEADLINE_SECS).as_millis();
    (at > now_ms && at - now_ms <= full)
        .then(|| Duration::from_millis((at - now_ms) as u64).saturating_sub(CHILD_MARGIN))
}

/// Called by both entry points before `run_guard_mode`. Only the Antigravity
/// worklist hook gets a deadline; on expiry it prints the deny and exits 0.
pub fn start(args: &[String]) {
    if args.first().map(String::as_str) != Some(HOOK) {
        return;
    }
    let now = now_ms();
    let inherited = std::env::var(DEADLINE_ENV)
        .ok()
        .and_then(|v| v.parse::<u128>().ok());
    let wait = child_wait(inherited, now).unwrap_or_else(|| {
        // The outermost deadline: hand its time to a routed child.
        let full = Duration::from_secs(ANTIGRAVITY_DEADLINE_SECS);
        std::env::set_var(DEADLINE_ENV, (now + full.as_millis()).to_string());
        full
    });
    watch(wait, std::io::stdout(), |code| std::process::exit(code));
}

/// Spawns the watchdog: after `wait` writes the deny line to `out` in one
/// write, flushes, and calls `exit(0)`. The process ending ends it.
fn watch<W, E>(wait: Duration, mut out: W, exit: E)
where
    W: Write + Send + 'static,
    E: FnOnce(i32) + Send + 'static,
{
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        let _ = out.write_all(deny_line(DEADLINE_DENY_REASON).as_bytes());
        let _ = out.flush();
        exit(0);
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
    fn deadline_prints_one_deny_in_one_write_and_exits_zero() {
        let sink = Sink::default();
        let (done_tx, done) = channel::<i32>();
        watch(Duration::from_millis(30), sink.clone(), move |c| {
            done_tx.send(c).unwrap()
        });
        assert_eq!(done.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
        let writes = sink.0.lock().unwrap();
        assert_eq!(writes.len(), 1, "the whole line goes out in one write");
        let line = String::from_utf8(writes[0].clone()).unwrap();
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["decision"], "deny");
        assert!(v["reason"].as_str().unwrap().contains("did not answer"));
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
        assert!(ANTIGRAVITY_DEADLINE_SECS < crate::ANTIGRAVITY_GUARD_TIMEOUT_SECS);
    }
}
