//! Read-only provider quota readings for the footer's limit figure and its dialog.
//!
//! Quotas belong to the account, not the project, so every Bram window on
//! the machine shares them: readings that arrive in one window (Claude's
//! statusLine relay, an Antigravity refresh, a Codex turn end) are written
//! to `<user state>/limits/<provider>.json`, and each window watches that
//! folder and emits `limits-changed` when a file in it changes.
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub providers: Vec<ProviderLimits>,
    /// The other providers, ranked for a switch from the current one by this
    /// project's history (limits-switch-target-from-history, Jon 2026-12-09:
    /// "'most room' is wrong"). The pane offers the first with room.
    #[serde(default)]
    pub switch_order: Vec<SwitchCandidate>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLimits {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<i64>,
    #[serde(default)]
    pub windows: Vec<LimitWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited: Option<Limited>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// The model the agent last reported answering with (Claude's statusLine
    /// `model.display_name`); the pane drops a cap's offer once it differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Per-model caps still in force, attached at read time from
    /// `model-caps.json`; never stored in the provider's own file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_caps: Vec<ModelCap>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u64>,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limited {
    pub resets_at_ms: i64,
    pub message: String,
    /// scope-opencode-usage-limits: what the limit covers, when it isn't the
    /// whole provider. Absent for a provider-wide limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<LimitScope>,
    /// The model whose call reported the limit (OpenCode's `model.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LimitScope {
    /// OpenCode's free usage, shared by its free models.
    Free,
    /// The one model named.
    Model,
    /// The error named no model: the last reply hit a limit, no more is known.
    Unknown,
}

/// limits-model-cap-offers-another-model: one model of an agent at its own
/// limit while the account's windows still have room (Claude's "You've hit
/// your Fable limit · resets Dec 13 at 5am (America/Los_Angeles)", session
/// a65074e6, 2026-12-11). Stored beside the readings in `model-caps.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCap {
    pub provider: String,
    pub model: String,
    /// `None` when the reset couldn't be read; the pane says "until it resets".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    pub seen_at_ms: i64,
    /// The model the pane offers instead, filled in at read time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_to: Option<String>,
}

#[derive(Deserialize)]
struct ClaudeStatus {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    model: Option<ClaudeModel>,
    #[serde(default)]
    rate_limits: Option<ClaudeRateLimits>,
    #[serde(default)]
    context_window: Option<ClaudeContextWindow>,
}

/// `context_window`: `total_input_tokens` is the current context (input plus
/// cache writes and reads) and, since Claude Code 2.1.336, `used_percentage`
/// is that figure against the session's auto-compact window (the full
/// `context_window_size` when auto-compact is off), per the statusLine docs.
/// Their ratio is the point where this Claude will compact, which it records
/// nowhere else Bram reads: about 395k on the "near 400K" default for 1M
/// models (Claude Code 2.1.334), 1M when the user set `autoCompactWindow` so.
#[derive(Deserialize, Default)]
struct ClaudeContextWindow {
    #[serde(default)]
    context_window_size: Option<u64>,
    #[serde(default)]
    total_input_tokens: Option<u64>,
    #[serde(default)]
    used_percentage: Option<f64>,
}

#[derive(Deserialize, Default)]
struct ClaudeModel {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Deserialize, Default)]
struct ClaudeRateLimits {
    #[serde(default)]
    five_hour: Option<ClaudeWindow>,
    #[serde(default)]
    seven_day: Option<ClaudeWindow>,
}

#[derive(Deserialize, Default)]
struct ClaudeWindow {
    #[serde(default)]
    used_percentage: Option<f64>,
    /// Unix epoch seconds.
    #[serde(default)]
    resets_at: Option<f64>,
}

/// Unix epoch seconds, as Claude sends its reset times, in milliseconds.
fn epoch_to_ms(seconds: f64) -> i64 {
    (seconds * 1000.0) as i64
}

/// A shared reading is rewritten when its content changes, or when the
/// stored one is older than this, so "as of" stays honest without a write
/// (and a refetch in every window) on each statusLine refresh.
const SHARED_RESTAMP_MS: i64 = 60_000;

fn now_ms() -> i64 {
    crate::unix_now_ms()
}

/// The window's name as the pane shows it: "5-hour", "Weekly", "Monthly".
/// Not `quota_window_label`'s "5h"/"weekly", which are trace keys.
fn window_name(minutes: u64) -> String {
    match crate::token_accounting::quota_window_label(minutes).as_str() {
        "5h" => "5-hour".into(),
        "weekly" => "Weekly".into(),
        "monthly" => "Monthly".into(),
        other => other.into(),
    }
}

/// A reset time of zero or before is a provider's "none" (Antigravity sends
/// the epoch for a pool the account doesn't have), not a reset in 1970.
fn real_reset(reset: Option<i64>) -> Option<i64> {
    reset.filter(|r| *r > 0)
}

fn window(
    label: String,
    group: Option<String>,
    minutes: Option<u64>,
    used: f64,
    reset: Option<i64>,
) -> LimitWindow {
    LimitWindow {
        label,
        group,
        window_minutes: minutes,
        used_percent: used,
        resets_at_ms: real_reset(reset),
    }
}

/// Refresh whether the provider is limited, for `now`. A provider is limited while any window is used up and its reset is still
/// ahead; it stays limited until the last such window resets.
fn settle(mut p: ProviderLimits, now: i64) -> ProviderLimits {
    if p.limited.as_ref().is_some_and(|l| l.resets_at_ms <= now) {
        p.limited = None;
    }
    if p.limited.is_none() {
        // Multi-pool providers (Antigravity's model groups) are provider-wide
        // limited only when every pool has an exhausted live window; one
        // exhausted pool leaves the other pools usable.
        let mut groups: Vec<Option<&str>> = Vec::new();
        for w in p.windows.iter().filter(|w| w.group.is_some()) {
            if !groups.contains(&w.group.as_deref()) {
                groups.push(w.group.as_deref());
            }
        }
        if groups.len() < 2 {
            // One pool: every window is in it, named or not.
            groups = vec![None];
        }
        // The last reset of each pool's used-up windows, if every pool has one.
        let used_up: Option<Vec<(i64, &str)>> = groups
            .iter()
            .map(|g| {
                p.windows
                    .iter()
                    .filter(|w| g.is_none() || w.group.as_deref() == *g)
                    .filter(|w| w.used_percent >= 100.0)
                    .filter_map(|w| Some((w.resets_at_ms.filter(|r| *r > now)?, w.label.as_str())))
                    .max_by_key(|(r, _)| *r)
            })
            .collect();
        let first = used_up.and_then(|v| v.into_iter().min_by_key(|(r, _)| *r));
        p.limited = first.map(|(resets_at_ms, label)| Limited {
            resets_at_ms,
            message: format!("{label} limit used up"),
            ..Default::default()
        });
    }
    p
}

// ---- the machine-wide store ------------------------------------------------

fn shared_dir() -> Option<PathBuf> {
    crate::user_state_dir().map(|d| d.join("limits"))
}

fn read_shared_in(dir: &Path, provider: &str) -> Option<ProviderLimits> {
    let bytes = std::fs::read(dir.join(format!("{provider}.json"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn read_shared(provider: &str) -> Option<ProviderLimits> {
    read_shared_in(&shared_dir()?, provider)
}

/// Whether `next` should replace `stored`: its content differs, or the
/// stored reading is old enough that its "as of" would mislead.
fn shared_needs_write(stored: Option<&ProviderLimits>, next: &ProviderLimits) -> bool {
    let Some(stored) = stored else {
        return true;
    };
    let content = |p: &ProviderLimits| {
        (
            p.windows
                .iter()
                .map(|w| {
                    (
                        w.label.clone(),
                        w.group.clone(),
                        w.used_percent,
                        w.resets_at_ms,
                    )
                })
                .collect::<Vec<_>>(),
            p.limited.clone(),
            p.unavailable.clone(),
            p.model.clone(),
        )
    };
    content(stored) != content(next)
        || next.as_of_ms.unwrap_or(0) - stored.as_of_ms.unwrap_or(0) >= SHARED_RESTAMP_MS
}

/// Publish one reading: write a temp file unique to this process and this
/// write, then rename. `crate::atomic_write_text`'s fixed `<provider>.tmp`
/// name is shared by every window, so two saving at the same moment could
/// rename the other's half-written bytes into place. The watcher ignores
/// non-`.json` files, so the temp never reads as a reading.
fn write_shared_json(path: &Path, body: &str) -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), seq));
    std::fs::write(&tmp, body).map_err(|e| format!("write {}: {}", tmp.display(), e))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {} -> {}: {}", tmp.display(), path.display(), e)
    })
}

fn write_shared_in(dir: &Path, reading: &ProviderLimits, force: bool) -> Result<bool, String> {
    let stored = read_shared_in(dir, &reading.provider);
    if !force && !shared_needs_write(stored.as_ref(), reading) {
        return Ok(false);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {}", dir.display(), e))?;
    let body = serde_json::to_string(reading).map_err(|e| e.to_string())?;
    write_shared_json(&dir.join(format!("{}.json", reading.provider)), &body)?;
    Ok(true)
}

/// Store a reading for every window. Without a running watcher, this window
/// signals its own pane directly.
fn publish<R: tauri::Runtime>(app: &AppHandle<R>, reading: &ProviderLimits, force: bool) {
    let Some(dir) = shared_dir() else {
        return;
    };
    match write_shared_in(&dir, reading, force) {
        Ok(true) => {
            crate::append_bram_trace_line(
                app,
                "limits",
                &format!("op=shared-write provider={}", reading.provider),
            );
            if !WATCHING.load(Ordering::SeqCst) {
                let _ = app.emit("limits-changed", ());
            }
        }
        Ok(false) => {}
        Err(e) => crate::append_bram_trace_line(
            app,
            "limits",
            &format!(
                "op=shared-write-fail provider={} error={}",
                reading.provider,
                e.replace(char::is_whitespace, "_")
            ),
        ),
    }
}

static WATCHING: AtomicBool = AtomicBool::new(false);

/// The window's own watcher runs for the life of the process; only a test
/// stops one.
static WATCH_STOP: AtomicBool = AtomicBool::new(false);

type StoreEvents = std::sync::mpsc::Receiver<notify::Result<notify::Event>>;

/// Attach a non-recursive watcher to the store folder, creating it first.
/// `None` when the folder or the platform's watcher is unavailable.
fn attach_watcher(dir: &Path) -> Option<(notify::RecommendedWatcher, StoreEvents)> {
    use notify::{recommended_watcher, RecursiveMode, Watcher};
    use std::sync::mpsc::channel;

    std::fs::create_dir_all(dir).ok()?;
    let (tx, events) = channel::<notify::Result<notify::Event>>();
    let mut watcher = recommended_watcher(tx).ok()?;
    watcher.watch(dir, RecursiveMode::NonRecursive).ok()?;
    Some((watcher, events))
}

/// Call `on_change` once per settled burst of `.json` writes, until `stop` is
/// set or the watcher goes away. Split out of `start_watcher` so a test can
/// drive it against a temp folder with no `AppHandle`.
fn pump_settled(events: &StoreEvents, stop: &AtomicBool, mut on_change: impl FnMut()) {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    // Poll so a test can stop a thread it started; a settle window absorbs
    // the several file events one write produces.
    const WATCH_POLL_MS: u64 = 250;
    const SETTLE_MS: u64 = 300;
    let is_reading = |ev: &notify::Event| {
        ev.paths
            .iter()
            .any(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
    };
    while !stop.load(Ordering::SeqCst) {
        match events.recv_timeout(Duration::from_millis(WATCH_POLL_MS)) {
            Ok(Ok(ev)) if is_reading(&ev) => {
                // One write is several file events; settle, then emit once.
                loop {
                    match events.recv_timeout(Duration::from_millis(SETTLE_MS)) {
                        Ok(_) => continue,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                on_change();
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Watch the shared folder and tell this window's pane when another window
/// (or this one) stores a reading. Started once at launch.
pub fn start_watcher<R: tauri::Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        let Some(dir) = shared_dir() else {
            return;
        };
        // `_watcher` stays bound: dropping it would stop the events.
        let Some((_watcher, events)) = attach_watcher(&dir) else {
            crate::append_bram_trace_line(&app, "limits", "op=watch-fail");
            return;
        };
        WATCHING.store(true, Ordering::SeqCst);
        crate::append_bram_trace_line(&app, "limits", "op=watch");
        pump_settled(&events, &WATCH_STOP, || {
            let _ = app.emit("limits-changed", ());
        });
        WATCHING.store(false, Ordering::SeqCst);
    });
}

// ---- Codex ------------------------------------------------------------------

/// What each rollout last read said, cached by the file's identity so a
/// refetch doesn't read it again.
type CodexKey = (PathBuf, u64, Option<std::time::SystemTime>);
static CODEX_CACHE: Mutex<Vec<(CodexKey, CodexScan)>> = Mutex::new(Vec::new());

/// Bytes read from the end of a rollout before falling back to the whole
/// file: token_count events are frequent, so the tail almost always holds one.
const CODEX_TAIL_BYTES: u64 = 512 * 1024;

/// Rollouts read, newest first, before giving up on finding a reading: a
/// reading older than this many sessions is too stale to show.
const CODEX_ROLLOUTS_SEARCHED: usize = 20;

/// One rollout's newest account reading, and the newest turn that finished
/// after it.
#[derive(Clone, Default)]
struct CodexScan {
    reading: Option<ProviderLimits>,
    turn: Option<CodexTurnEnd>,
}

#[derive(Clone, Copy)]
struct CodexTurnEnd {
    at_ms: i64,
    /// The account's usage limit refused it.
    refused: bool,
}

fn codex_scan_text(text: &str) -> CodexScan {
    let mut scan = CodexScan::default();
    for line in text.lines().rev() {
        if scan.turn.is_none() && line.contains("\"task_complete\"") {
            scan.turn = codex_turn_end(line);
        }
        if !line.contains("\"rate_limits\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(limits) = v.pointer("/payload/rate_limits").filter(|l| l.is_object()) else {
            continue;
        };
        // A reading for one model (`codex_model_caps_from_text`) isn't the
        // account's.
        if limits
            .get("limit_id")
            .and_then(|x| x.as_str())
            .is_some_and(|id| id != "codex")
        {
            continue;
        }
        // An empty `rate_limits` (no primary or secondary) says nothing
        // about the quota, so keep looking further back.
        let reading = codex_reading(limits, v.get("timestamp").and_then(|x| x.as_str()));
        if !reading.windows.is_empty() {
            scan.reading = Some(reading);
            break;
        }
    }
    scan
}

/// The account's reading across rollouts: the newest one, limited when the
/// newest turn finished since then was refused. Sessions overlap, so both are
/// picked by the events' own times, not by file.
fn codex_join<'a>(scans: impl Iterator<Item = &'a CodexScan> + Clone) -> Option<ProviderLimits> {
    let mut reading = scans
        .clone()
        .filter_map(|s| s.reading.as_ref())
        .max_by_key(|r| r.as_of_ms)?
        .clone();
    let turn = scans.filter_map(|s| s.turn).max_by_key(|t| t.at_ms);
    if let Some(t) = turn.filter(|t| t.refused && Some(t.at_ms) >= reading.as_of_ms) {
        reading.limited = codex_refused_window(&reading.windows, t.at_ms);
    }
    Some(reading)
}

/// `Some` when the line ends a turn. Codex's `rate_limit_reached_type` stays
/// null when the usage limit refuses one.
fn codex_turn_end(line: &str) -> Option<CodexTurnEnd> {
    let v = serde_json::from_str::<serde_json::Value>(line).ok()?;
    let text = |at: &str| v.pointer(at).and_then(|x| x.as_str());
    if text("/payload/type") != Some("task_complete") {
        return None;
    }
    Some(CodexTurnEnd {
        at_ms: text("/timestamp").and_then(crate::parse_iso_to_epoch_ms)?,
        refused: text("/payload/error/codex_error_info") == Some("usage_limit_exceeded"),
    })
}

/// The window a refusal at `at` was for. The last reading before one is often
/// 97 to 99%, so `settle`'s 100% misses it: of 20 recorded refusals with a
/// reading, 19 had the most used window at 97% or more, and it was the one
/// Codex's message gave the reset of. The other's reading had expired.
fn codex_refused_window(windows: &[LimitWindow], at: i64) -> Option<Limited> {
    let w = windows
        .iter()
        .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
        .filter(|w| w.used_percent >= 90.0)?;
    Some(Limited {
        resets_at_ms: w.resets_at_ms.filter(|r| *r > at)?,
        message: format!("{} limit used up", w.label),
        ..Default::default()
    })
}

fn codex_reading(v: &serde_json::Value, timestamp: Option<&str>) -> ProviderLimits {
    let mut out = ProviderLimits {
        provider: "codex".into(),
        as_of_ms: timestamp.and_then(crate::parse_iso_to_epoch_ms),
        ..Default::default()
    };
    for slot in ["primary", "secondary"] {
        let Some(w) = v.get(slot) else { continue };
        let minutes = w.get("window_minutes").and_then(|x| x.as_u64());
        let Some(used) = w.get("used_percent").and_then(|x| x.as_f64()) else {
            continue;
        };
        // The slot name (`primary`/`secondary`) is Codex's field name, not
        // something the reader needs, so it isn't shown.
        let label = minutes.map(window_name).unwrap_or_else(|| "Usage".into());
        let reset = w
            .get("resets_at")
            .and_then(|x| x.as_i64())
            .map(|s| s.saturating_mul(1000));
        out.windows.push(window(label, None, minutes, used, reset));
    }
    out
}

fn codex_scan_file(path: &Path) -> Option<CodexScan> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(CODEX_TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let tail = codex_scan_text(&String::from_utf8_lossy(&bytes));
    if tail.reading.is_some() || start == 0 {
        return Some(tail);
    }
    let whole = std::fs::read(path).ok()?;
    Some(codex_scan_text(&String::from_utf8_lossy(&whole)))
}

/// Join the rollouts (newest first) that can still matter. A file holds nothing
/// newer than its mtime, and only a turn finished after the newest reading
/// counts, so the first file last written before that reading ends the walk:
/// what is opened is the reading's file and those written since it.
fn codex_reading_in_rollouts(
    stamped: Vec<(Option<std::time::SystemTime>, u64, PathBuf)>,
    cache: &mut Vec<(CodexKey, CodexScan)>,
) -> Option<ProviderLimits> {
    let mut scanned: Vec<(CodexKey, CodexScan)> = Vec::new();
    let mut newest_reading: Option<i64> = None;
    for (modified, len, path) in stamped.into_iter().take(CODEX_ROLLOUTS_SEARCHED) {
        let written_ms = modified
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        if written_ms.zip(newest_reading).is_some_and(|(w, r)| w < r) {
            break;
        }
        let key: CodexKey = (path, len, modified);
        let cached = cache
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| s.clone());
        let Some(scan) = cached.or_else(|| codex_scan_file(&key.0)) else {
            continue;
        };
        newest_reading = newest_reading.max(scan.reading.as_ref().and_then(|r| r.as_of_ms));
        scanned.push((key, scan));
    }
    *cache = scanned;
    codex_join(cache.iter().map(|(_, s)| s))
}

/// Codex's rollouts with their mtime and length, newest first.
fn codex_rollouts_newest_first() -> Vec<(Option<std::time::SystemTime>, u64, PathBuf)> {
    let mut paths = Vec::new();
    if let Some(home) = crate::home_dir() {
        let base = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        let _ = crate::collect_codex_session_paths(&base.join("sessions"), &mut paths);
    }
    let mut stamped: Vec<(Option<std::time::SystemTime>, u64, PathBuf)> = paths
        .into_iter()
        .filter_map(|p| {
            let m = std::fs::metadata(&p).ok()?;
            Some((m.modified().ok(), m.len(), p))
        })
        .collect();
    stamped.sort_by(|a, b| b.0.cmp(&a.0));
    stamped
}

fn codex() -> ProviderLimits {
    let mut cache = CODEX_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    codex_reading_in_rollouts(codex_rollouts_newest_first(), &mut cache).unwrap_or_else(|| {
        ProviderLimits {
            provider: "codex".into(),
            unavailable: Some("No Codex rate limit reading found in local rollouts".into()),
            ..Default::default()
        }
    })
}

/// A Codex turn ended in this window: store the fresh reading so every
/// window's pane refetches.
pub fn codex_turn_ended<R: tauri::Runtime>(app: &AppHandle<R>) {
    let reading = codex();
    if reading.unavailable.is_none() {
        publish(app, &reading, false);
    }
    let newest = codex_rollouts_newest_first().into_iter().next();
    if let Some((_, len, path)) = newest {
        let tail = std::fs::File::open(&path).ok().and_then(|mut f| {
            f.seek(SeekFrom::Start(len.saturating_sub(CODEX_TAIL_BYTES)))
                .ok()?;
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes).ok()?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        });
        for cap in tail
            .map(|t| codex_model_caps_from_text(&t, now_ms()))
            .unwrap_or_default()
        {
            note_model_cap(app, cap);
        }
    }
}

/// Codex's per-model caps in a rollout: a `rate_limits` reading whose
/// `limit_id` isn't the account's `codex` names its model in `limit_name`
/// (rollout 2026-07-16: `limit_id: "codex_bengalfox"`, `limit_name:
/// "GPT-5.3-Codex-Spark"`, a weekly primary). The newest reading per limit
/// decides; it is a cap when Codex says the limit was reached or a window is
/// used up with its reset ahead. No reached per-model reading has been seen
/// on this machine yet, so this follows the shape of the readings, not a hit.
fn codex_model_caps_from_text(text: &str, now: i64) -> Vec<ModelCap> {
    let mut decided = std::collections::HashSet::new();
    let mut caps = Vec::new();
    for line in text.lines().rev() {
        if !line.contains("\"limit_name\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(limits) = v.pointer("/payload/rate_limits") else {
            continue;
        };
        let Some(id) = limits.get("limit_id").and_then(|x| x.as_str()) else {
            continue;
        };
        if id == "codex" || !decided.insert(id.to_string()) {
            continue;
        }
        let Some(name) = limits.get("limit_name").and_then(|x| x.as_str()) else {
            continue;
        };
        let reached = limits
            .get("rate_limit_reached_type")
            .is_some_and(|x| !x.is_null());
        let slots: Vec<(f64, Option<i64>)> = ["primary", "secondary"]
            .iter()
            .filter_map(|slot| {
                let w = limits.get(*slot)?;
                let used = w.get("used_percent")?.as_f64()?;
                let reset = w
                    .get("resets_at")
                    .and_then(|x| x.as_i64())
                    .map(|s| s.saturating_mul(1000));
                Some((used, reset))
            })
            .collect();
        let exhausted = slots
            .iter()
            .filter(|(used, _)| *used >= 100.0)
            .filter_map(|(_, r)| *r)
            .max();
        if !reached && exhausted.is_none() {
            continue;
        }
        let reset = exhausted.or_else(|| slots.iter().filter_map(|(_, r)| *r).max());
        if reset.is_some_and(|r| r <= now) {
            continue;
        }
        caps.push(ModelCap {
            provider: "codex".into(),
            model: name.to_string(),
            resets_at_ms: reset,
            seen_at_ms: v
                .get("timestamp")
                .and_then(|x| x.as_str())
                .and_then(crate::parse_iso_to_epoch_ms)
                .unwrap_or(now),
            switch_to: None,
        });
    }
    caps
}

// ---- Claude -----------------------------------------------------------------

fn claude_reading(data: &ClaudeStatus) -> ProviderLimits {
    let mut out = ProviderLimits {
        provider: "claude".into(),
        as_of_ms: Some(now_ms()),
        model: data
            .model
            .as_ref()
            .and_then(|m| m.display_name.clone().or_else(|| m.id.clone())),
        ..Default::default()
    };
    if let Some(r) = &data.rate_limits {
        for (minutes, w) in [(300, &r.five_hour), (10080, &r.seven_day)] {
            if let Some(w) = w {
                if let Some(used) = w.used_percentage {
                    let reset = w.resets_at.map(epoch_to_ms);
                    out.windows.push(window(
                        window_name(minutes),
                        None,
                        Some(minutes),
                        used,
                        reset,
                    ));
                }
            }
        }
    }
    out
}

/// A payload without one of Claude's windows doesn't say the window is gone
/// (a live capture, Claude Code 2.1.340, carried both; nothing shows what an
/// absent one means), so the stored window is kept, still marked with the
/// reading time it came from. A stored window whose reset has passed is
/// dropped: its number no longer describes anything.
fn merge_claude(
    stored: Option<&ProviderLimits>,
    mut next: ProviderLimits,
    now: i64,
) -> ProviderLimits {
    let Some(stored) = stored else { return next };
    for old in &stored.windows {
        let present = next
            .windows
            .iter()
            .any(|w| w.window_minutes == old.window_minutes);
        let still_current = old.resets_at_ms.is_some_and(|r| r > now);
        if !present && still_current {
            next.windows.push(old.clone());
        }
    }
    next.windows.sort_by_key(|w| w.window_minutes);
    next
}

fn claude_placeholder() -> ProviderLimits {
    ProviderLimits {
        provider: "claude".into(),
        unavailable: Some(
            "Claude reports its limits only in sessions Bram starts, after its first reply".into(),
        ),
        ..Default::default()
    }
}

// ---- OpenCode ---------------------------------------------------------------

fn opencode() -> ProviderLimits {
    let Some(conn) = crate::opencode_open_db() else {
        return opencode_from_hit(None, now_ms(), Some("OpenCode database not found"));
    };
    let hit = conn
        .prepare(
            // Narrow to rows that can hold a limit error before LIMIT, so a
            // limit still in force isn't pushed out by newer replies.
            "SELECT time_created, data FROM session_message WHERE type='assistant' AND data LIKE '%retryAfterMs%' ORDER BY time_created DESC LIMIT 1000",
        )
        .ok()
        .and_then(|mut stmt| {
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .ok()?;
            rows.flatten().find_map(|(created, data)| {
                let value = serde_json::from_str::<serde_json::Value>(&data).ok()?;
                opencode_hit(created, &value)
            })
        });
    opencode_from_hit(hit, now_ms(), None)
}

/// An OpenCode turn ended (or failed) in this window. OpenCode's database is
/// machine-wide, so every window reads the limit itself; storing a reading
/// that is limited only signals the other windows to read again.
pub fn opencode_turn_ended<R: tauri::Runtime>(app: &AppHandle<R>) {
    let reading = opencode();
    if reading.limited.is_some() {
        publish(app, &reading, false);
    }
}

/// One OpenCode limit error: when it came, how long it lasts, and what it
/// covers. OpenCode runs many models through many services, so a limit is
/// one model's or one pool's, never OpenCode's as a whole (2026-12-20: its
/// free model was limited at 8:56 while a paid one answered at 9:33).
#[derive(Clone, Debug, PartialEq)]
struct OpencodeHit {
    created_ms: i64,
    retry_ms: i64,
    scope: LimitScope,
    model: Option<String>,
}

/// The limit a stored assistant message records, if it records one. The
/// message's own `model.id` names what was limited;
/// `provider.free-limit` is OpenCode's free usage, shared by its free models.
fn opencode_hit(created_ms: i64, v: &serde_json::Value) -> Option<OpencodeHit> {
    let retry_ms = open_code_limit(v)?;
    let model = v
        .pointer("/model/id")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let free = v.pointer("/error/type").and_then(|x| x.as_str()) == Some("provider.free-limit");
    let scope = match (free, model.is_some()) {
        (true, _) => LimitScope::Free,
        (false, true) => LimitScope::Model,
        (false, false) => LimitScope::Unknown,
    };
    Some(OpencodeHit {
        created_ms,
        retry_ms,
        scope,
        model,
    })
}

/// OpenCode's newest limit error, as a reading. A limit whose retry time has
/// passed is over, so it reads as no limit, not as "Limited".
fn opencode_from_hit(hit: Option<OpencodeHit>, now: i64, missing: Option<&str>) -> ProviderLimits {
    let mut out = ProviderLimits {
        provider: "opencode".into(),
        ..Default::default()
    };
    match hit {
        Some(hit) if hit.created_ms.saturating_add(hit.retry_ms) > now => {
            out.as_of_ms = Some(hit.created_ms);
            let on = hit.model.as_deref().unwrap_or("a model");
            out.limited = Some(Limited {
                resets_at_ms: hit.created_ms.saturating_add(hit.retry_ms),
                message: match hit.scope {
                    LimitScope::Free => format!("Free usage limit reached on {on}"),
                    LimitScope::Model => format!("{on} reported a usage limit"),
                    LimitScope::Unknown => "The last reply reported a usage limit".into(),
                },
                scope: Some(hit.scope),
                model: hit.model,
            });
        }
        _ => {
            out.unavailable = Some(
                missing
                    .unwrap_or("OpenCode reports a limit only after one of its models hits it")
                    .into(),
            );
        }
    }
    out
}

fn open_code_limit(v: &serde_json::Value) -> Option<i64> {
    let err = v.get("error").unwrap_or(v);
    let kind = err.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let status = err.get("status").and_then(|x| x.as_i64()).unwrap_or(0);
    let retry = err.get("retryAfterMs").and_then(|x| x.as_i64())?;
    (kind == "provider.free-limit" || status == 429).then_some(retry)
}

// ---- Antigravity ------------------------------------------------------------

fn antigravity_windows(v: &serde_json::Value) -> Vec<LimitWindow> {
    let mut windows = Vec::new();
    for group in v
        .pointer("/command/data/groups")
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
    {
        let group_name = group
            .get("name")
            .and_then(|x| x.as_str())
            .map(str::to_owned);
        for b in group
            .get("buckets")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
        {
            let Some(remaining) = b.get("remaining_fraction").and_then(|x| x.as_f64()) else {
                continue;
            };
            let reset = b
                .get("reset_time")
                .and_then(|x| x.as_str())
                .and_then(crate::parse_iso_to_epoch_ms);
            // A pool at 0% whose reset is the epoch is one the account
            // doesn't have (a free account's "Claude and GPT models").
            if remaining >= 1.0 && reset.is_some_and(|r| r <= 0) {
                continue;
            }
            let label = b
                .get("window")
                .and_then(|x| x.as_str())
                .or_else(|| b.get("name").and_then(|x| x.as_str()))
                .unwrap_or("usage");
            windows.push(window(
                label.into(),
                group_name.clone(),
                None,
                (1.0 - remaining) * 100.0,
                reset,
            ));
        }
    }
    windows
}

fn antigravity_placeholder() -> ProviderLimits {
    ProviderLimits {
        provider: "antigravity".into(),
        unavailable: Some("Not read yet. Opening this dialog asks Antigravity.".into()),
        ..Default::default()
    }
}

/// `agy -p /usage --output-format json`.
fn agy_usage_command() -> std::process::Command {
    crate::npm_cli_command("agy", &["-p", "/usage", "--output-format", "json"])
}

/// Run `command` and collect its stdout, killing it after `limit`. Stdout is
/// drained on its own thread while waiting: read only after exit, an output
/// larger than the pipe buffer would block the child until the timeout.
fn run_with_timeout(
    mut command: std::process::Command,
    limit: std::time::Duration,
) -> std::io::Result<(std::process::ExitStatus, Vec<u8>)> {
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.read_to_end(&mut bytes);
        }
        bytes
    });
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if started.elapsed() < limit => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            None => {
                let _ = child.kill();
                let _ = child.wait();
                // Not joined: through `cmd.exe` the real `agy` can outlive
                // the kill and hold the pipe open; the reader ends with it.
                drop(reader);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "timed out",
                ));
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    Ok((status, bytes))
}

/// Whether an `agy /usage` is under way in this process. Two windows opening
/// the dialog together would otherwise spawn two and race to write the
/// shared file (Jon's review of PR #524, finding 11).
static AGY_RUNNING: AtomicBool = AtomicBool::new(false);

/// The one `agy` run; dropping it releases the claim on every path out.
struct AgyRun(&'static AtomicBool);

/// Claims `running`; `None` while another holds it.
fn begin_agy_run_with(running: &'static AtomicBool) -> Option<AgyRun> {
    (!running.swap(true, Ordering::SeqCst)).then_some(AgyRun(running))
}

/// Claims the run; `None` while another holds it.
fn begin_agy_run() -> Option<AgyRun> {
    begin_agy_run_with(&AGY_RUNNING)
}

impl Drop for AgyRun {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Parse a compact `"XhYmZs"` duration token (such as `"2h34m51s"`,
/// `"125h7m40s"`, `"7m40s"`, `"45s"`, `"2h30m"`), returning milliseconds.
/// Rejects prose durations like `"1 hour, 39 minutes"`.
fn parse_compact_duration_ms(token: &str) -> Option<i64> {
    if token.is_empty() {
        return None;
    }
    let bytes = token.as_bytes();
    let mut i = 0;
    let mut prev_rank: i8 = -1;
    let mut total_secs: u64 = 0;
    let mut any = false;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start || i >= bytes.len() {
            return None;
        }
        let value: u64 = token[start..i].parse().ok()?;
        let unit = (bytes[i] as char).to_ascii_lowercase();
        i += 1;
        let (rank, mult) = match unit {
            'h' => (0i8, 3600u64),
            'm' => (1i8, 60u64),
            's' => (2i8, 1u64),
            _ => return None,
        };
        if rank <= prev_rank {
            return None;
        }
        prev_rank = rank;
        total_secs = total_secs.checked_add(value.checked_mul(mult)?)?;
        any = true;
    }
    any.then(|| {
        total_secs
            .checked_mul(1000)
            .and_then(|ms| i64::try_from(ms).ok())
    })
    .flatten()
}

/// Parse `"Resets in XhYmZs"` (case-insensitive) from `text`, returning the
/// duration in milliseconds. Prose like `"1 hour, 39 minutes"` returns `None`.
pub fn parse_agy_resets_in_ms(text: &str) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(rel) = lower[offset..].find("resets in") {
        let after_idx = offset + rel + "resets in".len();
        let rest = &text[after_idx..];
        if !rest.chars().next().is_some_and(char::is_whitespace) {
            offset = after_idx;
            continue;
        }
        let trimmed = rest.trim_start();
        let token_end = trimmed
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(trimmed.len());
        if let Some(ms) = parse_compact_duration_ms(&trimmed[..token_end]) {
            return Some(ms);
        }
        offset = after_idx;
    }
    None
}

/// Build a `Limited` reading when an Antigravity error carries quota wording
/// and a compact `"Resets in XhYmZs"` duration.
fn antigravity_quota_limit_from_error(text: &str, now: i64) -> Option<Limited> {
    let lower = text.to_ascii_lowercase();
    if !lower.contains("quota") {
        return None;
    }
    let duration_ms = parse_agy_resets_in_ms(text).filter(|ms| *ms > 0)?;
    Some(Limited {
        resets_at_ms: now.checked_add(duration_ms)?,
        message: text.trim().to_string(),
        ..Default::default()
    })
}

fn antigravity_reading_for_error(
    stored: Option<ProviderLimits>,
    text: &str,
    now: i64,
) -> Option<ProviderLimits> {
    let limited = antigravity_quota_limit_from_error(text, now)?;
    let mut out = stored.unwrap_or_else(antigravity_placeholder);
    out.as_of_ms = Some(now);
    out.limited = Some(limited);
    out.unavailable = None;
    Some(out)
}

/// Run `agy /usage` (up to 30 s) on Refresh, turn end, or error. A plain read
/// uses the shared reading. The caller holds the `AgyRun`.
fn antigravity_run<R: tauri::Runtime>(app: &AppHandle<R>, cause: &str) -> ProviderLimits {
    let mut out = ProviderLimits {
        provider: "antigravity".into(),
        as_of_ms: Some(now_ms()),
        ..Default::default()
    };
    let output = run_with_timeout(agy_usage_command(), std::time::Duration::from_secs(30));
    match output {
        Ok((status, stdout)) if status.success() => {
            match serde_json::from_slice::<serde_json::Value>(&stdout) {
                Ok(v) => {
                    out.windows = antigravity_windows(&v);
                    if out.windows.is_empty() {
                        out.unavailable = Some("agy returned no usage buckets".into());
                    }
                }
                Err(_) => out.unavailable = Some("agy returned invalid usage JSON".into()),
            }
        }
        Ok(_) => out.unavailable = Some("agy /usage failed or requires sign-in".into()),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            out.unavailable = Some("agy /usage timed out after 30 seconds".into())
        }
        Err(_) => out.unavailable = Some("agy command not found".into()),
    }
    crate::append_bram_trace_line(
        app,
        "limits",
        &format!(
            "op={} cause={} provider=antigravity",
            if out.unavailable.is_some() {
                "agy-fail"
            } else {
                "agy-run"
            },
            cause
        ),
    );
    out
}

fn try_spawn_agy_run_with<F>(running: &'static AtomicBool, work: F) -> bool
where
    F: FnOnce() + Send + 'static,
{
    let Some(run) = begin_agy_run_with(running) else {
        return false;
    };
    std::thread::spawn(move || {
        let _run = run;
        work();
    });
    true
}

/// The stored reading, when `reading` is a failed `agy /usage` that must not
/// replace it: a live `limited` or stored windows outlast a transient failure,
/// and their own reading time says how old they are.
fn agy_reading_to_keep(
    reading: &ProviderLimits,
    stored: Option<ProviderLimits>,
    now: i64,
) -> Option<ProviderLimits> {
    reading.unavailable.as_ref()?;
    stored.filter(|s| {
        s.limited.as_ref().is_some_and(|l| l.resets_at_ms > now) || !s.windows.is_empty()
    })
}

fn spawn_antigravity_refresh<R: tauri::Runtime>(app: &AppHandle<R>, cause: &'static str) {
    let app_for_run = app.clone();
    if !try_spawn_agy_run_with(&AGY_RUNNING, move || {
        let reading = antigravity_run(&app_for_run, cause);
        if agy_reading_to_keep(&reading, read_shared("antigravity"), now_ms()).is_none() {
            publish(&app_for_run, &reading, true);
        }
    }) {
        crate::append_bram_trace_line(
            app,
            "limits",
            &format!("op=antigravity-busy cause={cause} provider=antigravity"),
        );
    }
}

/// An Antigravity turn ended in this window: refresh `agy /usage` on a
/// background thread unless another run is already under way.
pub fn antigravity_turn_ended<R: tauri::Runtime>(app: &AppHandle<R>) {
    spawn_antigravity_refresh(app, "turn-end");
}

/// An Antigravity turn reported an error: record a quota `limited` reading
/// immediately if present, then refresh `agy /usage` in the background.
pub fn antigravity_note_error<R: tauri::Runtime>(app: &AppHandle<R>, text: &str, now: i64) {
    if let Some(reading) = antigravity_reading_for_error(read_shared("antigravity"), text, now) {
        publish(app, &reading, true);
    }
    spawn_antigravity_refresh(app, "error");
}

// ---- routes -----------------------------------------------------------------

fn readings<R: tauri::Runtime>(app: &AppHandle<R>, refresh_antigravity: bool) -> Limits {
    let now = now_ms();
    let switch_order = switch_order(app);
    // Claimed only for a refresh: a plain read that held it would make a
    // turn-end refresh find it busy and skip agy.
    let run = refresh_antigravity.then(begin_agy_run);
    let antigravity = match run {
        Some(Some(_run)) => {
            let reading = antigravity_run(app, "refresh");
            match agy_reading_to_keep(&reading, read_shared("antigravity"), now) {
                Some(stored) => stored,
                None => {
                    publish(app, &reading, true);
                    reading
                }
            }
        }
        Some(None) => {
            // Another window's refresh is running; its write will reach this
            // window through the watcher.
            crate::append_bram_trace_line(
                app,
                "limits",
                "op=antigravity-busy cause=refresh provider=antigravity",
            );
            read_shared("antigravity").unwrap_or_else(antigravity_placeholder)
        }
        None => read_shared("antigravity").unwrap_or_else(antigravity_placeholder),
    };
    let claude = read_shared("claude").unwrap_or_else(claude_placeholder);
    let caps = shared_dir().map(|d| read_caps_in(&d)).unwrap_or_default();
    Limits {
        providers: [codex(), claude, antigravity, opencode()]
            .into_iter()
            .map(|p| attach_caps(settle(p, now), &caps, now))
            .collect(),
        switch_order,
    }
}

pub fn get_route<R: tauri::Runtime>(app: &AppHandle<R>, query: &str) -> Vec<u8> {
    let refresh = query.split('&').any(|p| p == "refresh=antigravity");
    let result = readings(app, refresh);
    crate::append_bram_trace_line(app, "limits", "op=read");
    crate::append_bram_trace_line(
        app,
        "limits",
        &format!(
            "op=switch-order current={} order={}",
            crate::current_provider(app)
                .map(crate::session_provider_label)
                .unwrap_or("-"),
            switch_order_trace(&result.switch_order)
        ),
    );
    serde_json::to_vec(&result).unwrap_or_else(|_| b"{\"providers\":[]}".to_vec())
}

// ---- Switch order --------------------------------------------------------------

/// The rule that placed a provider in `switchOrder`; the pane's "Why Codex?"
/// dialog names it in plain words.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwitchReason {
    /// A member of the current session's group: the one a switch resumes.
    Partner,
    /// Paired with the current provider in this project's groups, most often first.
    PairedHere,
    /// Has the newest session file of the remaining providers in this project.
    RecentHere,
    /// The rest, in the route's fixed order.
    Default,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchCandidate {
    pub provider: String,
    pub reason: SwitchReason,
}

/// The fixed order, used to break ties and to place what history doesn't.
pub const SWITCH_PROVIDERS: [&str; 4] = ["codex", "antigravity", "opencode", "claude"];

/// What this project's history says about switches from `current`.
#[derive(Debug, Default, PartialEq)]
pub struct SwitchHistory {
    /// Providers with a session in the current session's group.
    pub partners: Vec<String>,
    /// Groups in this project pairing `current` with each provider.
    pub paired: std::collections::HashMap<String, usize>,
    /// The newest session file's mtime (seconds) per provider in this project.
    pub recent: std::collections::HashMap<String, u64>,
}

/// Rank the other providers for a switch from `current`: partners first,
/// then by how often this project has paired `current` with them, then by
/// their newest session here, then the fixed order. Each provider once, with
/// the first rule that placed it; `current` left out.
pub fn rank_switch_targets(current: &str, history: &SwitchHistory) -> Vec<SwitchCandidate> {
    let mut out: Vec<SwitchCandidate> = Vec::new();
    let place = |provider: &str, reason: SwitchReason, out: &mut Vec<SwitchCandidate>| {
        if provider != current
            && SWITCH_PROVIDERS.contains(&provider)
            && !out.iter().any(|c| c.provider == provider)
        {
            out.push(SwitchCandidate {
                provider: provider.to_string(),
                reason,
            });
        }
    };
    let fixed_rank = |p: &str| {
        SWITCH_PROVIDERS
            .iter()
            .position(|q| *q == p)
            .unwrap_or(usize::MAX)
    };
    for p in SWITCH_PROVIDERS.iter() {
        if history.partners.iter().any(|q| q == p) {
            place(p, SwitchReason::Partner, &mut out);
        }
    }
    let mut paired: Vec<(&String, &usize)> =
        history.paired.iter().filter(|(_, n)| **n > 0).collect();
    paired.sort_by(|a, b| {
        b.1.cmp(a.1)
            .then_with(|| fixed_rank(a.0).cmp(&fixed_rank(b.0)))
    });
    for (p, _) in paired {
        place(p, SwitchReason::PairedHere, &mut out);
    }
    let mut recent: Vec<(&String, &u64)> = history.recent.iter().filter(|(_, t)| **t > 0).collect();
    recent.sort_by(|a, b| {
        b.1.cmp(a.1)
            .then_with(|| fixed_rank(a.0).cmp(&fixed_rank(b.0)))
    });
    for (p, _) in recent {
        place(p, SwitchReason::RecentHere, &mut out);
    }
    for p in SWITCH_PROVIDERS.iter() {
        place(p, SwitchReason::Default, &mut out);
    }
    out
}

/// This project's switch history for the current session, from the session
/// groups the host already keeps (`worklist_state`) and the providers' session
/// files; the same lookups the Sessions tab's switch uses.
fn switch_history<R: tauri::Runtime>(app: &AppHandle<R>, current: &str) -> SwitchHistory {
    let mut history = SwitchHistory::default();
    let snapshot = crate::worklist_state_open(app)
        .and_then(|conn| crate::worklist_state::group_snapshot(&conn).ok());
    if let Some(snap) = snapshot.as_ref() {
        let live =
            crate::SessionProvider::from_str(current).and_then(|p| crate::live_session_id(app, p));
        if let Some(sid) = live.as_deref() {
            if let Some(g) = snap.group_of(current, sid) {
                history.partners = g
                    .members
                    .into_iter()
                    .map(|(p, _)| p)
                    .filter(|p| p != current)
                    .collect();
            }
        }
        for g in snap.groups() {
            if !g.members.iter().any(|(p, _)| p == current) {
                continue;
            }
            for (p, _) in g.members {
                if p != current {
                    *history.paired.entry(p).or_insert(0) += 1;
                }
            }
        }
    }
    for p in SWITCH_PROVIDERS.iter().filter(|p| **p != current) {
        let Some(provider) = crate::SessionProvider::from_str(p) else {
            continue;
        };
        let newest = crate::sessions_for_provider(app, Some(provider), None)
            .ok()
            .and_then(|(_, sessions)| sessions.iter().map(|s| s.mtime).max());
        if let Some(t) = newest {
            history.recent.insert(p.to_string(), t);
        }
    }
    history
}

fn switch_order<R: tauri::Runtime>(app: &AppHandle<R>) -> Vec<SwitchCandidate> {
    let Some(current) = crate::current_provider(app).map(crate::session_provider_label) else {
        return Vec::new();
    };
    rank_switch_targets(current, &switch_history(app, current))
}

fn switch_order_trace(order: &[SwitchCandidate]) -> String {
    if order.is_empty() {
        return "-".into();
    }
    order
        .iter()
        .map(|c| {
            format!(
                "{}:{}",
                c.provider,
                serde_json::to_value(c.reason)
                    .ok()
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

// ---- Claude's compaction point ----------------------------------------------

/// Each Claude session's compaction point, as its statusLine last implied it,
/// with the `used_percentage` it was derived from and the window it was for. Kept per session and in
/// memory only: it is this window's own session, posted to this window's
/// port, and the next reply after a restart reports it again.
static CLAUDE_POINTS: OnceLock<Mutex<std::collections::HashMap<String, (u64, u8, Option<u64>)>>> =
    OnceLock::new();

/// The lowest `used_percentage` worth deriving from. It arrives as a whole
/// number, so at 1% the point can be off by half; at 5%, by a tenth.
const CLAUDE_POINT_MIN_PERCENT: f64 = 5.0;

/// The session's real window, for the trace.
fn claude_window_size(data: &ClaudeStatus) -> Option<u64> {
    data.context_window
        .as_ref()
        .and_then(|c| c.context_window_size)
        .filter(|n| *n > 0)
}

/// The compaction point a payload implies, `total_input_tokens × 100 /
/// used_percentage`, with the whole percentage it came from. `None` early in
/// a session (under 5% used) or when the payload lacks the fields.
fn claude_compaction_point_of(data: &ClaudeStatus) -> Option<(u64, u8)> {
    let c = data.context_window.as_ref()?;
    let tokens = c.total_input_tokens.filter(|n| *n > 0)?;
    let pct = c
        .used_percentage
        .filter(|p| (CLAUDE_POINT_MIN_PERCENT..=100.0).contains(p))?;
    let point = (tokens as f64 * 100.0 / pct).round() as u64;
    Some((point, pct.round() as u8))
}

/// Claude rounds the percentage to a whole number. Inverting the two
/// half-point bounds gives the range of possible compaction points.
fn claude_point_bounds(point: u64, percent: u8) -> (f64, f64) {
    let pct = f64::from(percent);
    let scaled_tokens = point as f64 * pct;
    (scaled_tokens / (pct + 0.5), scaled_tokens / (pct - 0.5))
}

/// Whether two rounded readings can describe the same compaction point.
fn claude_points_agree(a: (u64, u8), b: (u64, u8)) -> bool {
    let (a_min, a_max) = claude_point_bounds(a.0, a.1);
    let (b_min, b_max) = claude_point_bounds(b.0, b.1);
    a_min <= b_max && b_min <= a_max
}

/// Record the point `data` implies for `session` unless the stored one came
/// from a higher `used_percentage`: a later, sharper reading replaces an
/// earlier one, and the coarse readings after a compaction don't undo it.
/// Two things do: a coarser reading that can't describe the stored point (a
/// new /autocompact setting, with the model's window unchanged), and a post
/// naming another window (`/model` to a larger one), which drops the stored
/// point as the old window's. A post naming none says nothing about it. True
/// when the stored point changed.
fn note_claude_status(session: &str, data: &ClaudeStatus) -> bool {
    let window = claude_window_size(data);
    let map = CLAUDE_POINTS.get_or_init(|| Mutex::new(Default::default()));
    let Ok(mut g) = map.lock() else { return false };
    let before = g.get(session).map(|(point, _, _)| *point);
    let resized = |old: Option<u64>| window.is_some() && old.is_some() && old != window;
    if g.get(session).is_some_and(|(_, _, old)| resized(*old)) {
        g.remove(session);
    }
    let prev = g.get(session).copied();
    if let Some((point, percent)) = claude_compaction_point_of(data) {
        let keep = prev.is_some_and(|(stored, p, _)| {
            p > percent && claude_points_agree((stored, p), (point, percent))
        });
        if !keep {
            let window = window.or(prev.and_then(|(_, _, w)| w));
            g.insert(session.to_string(), (point, percent, window));
        }
    }
    g.get(session).map(|(point, _, _)| *point) != before
}

/// The compaction point Claude's statusLine implied for `session`, if it has
/// posted. The new-session threshold uses it as its `reported` basis, ahead
/// of a measured compaction or the shipped default (PR #524).
pub fn claude_compaction_point(session: &str) -> Option<u64> {
    CLAUDE_POINTS
        .get()?
        .lock()
        .ok()?
        .get(session)
        .map(|(p, _, _)| *p)
}

/// One `claude.json` per machine, not per account. Claude Code's statusLine
/// payload names no account or config dir (the documented schema has `cwd`,
/// `session_id`, `version` and usage fields, nothing that identifies the
/// login), so two Claude accounts on one machine overwrite each other's
/// reading. Keying the file would need an identity the relay doesn't carry.
pub fn claude_post<R: tauri::Runtime>(app: &AppHandle<R>, body: &[u8]) -> (u16, Vec<u8>) {
    let Ok(data) = serde_json::from_slice::<ClaudeStatus>(body) else {
        return (400, b"{\"error\":\"invalid statusLine JSON\"}".to_vec());
    };
    let fresh = claude_reading(&data);
    let size = claude_window_size(&data);
    let point = claude_compaction_point_of(&data);
    let dash = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_else(|| "-".into());
    crate::append_bram_trace_line(
        app,
        "limits",
        &format!(
            "op=claude-post provider=claude session={} windows={} window={} point={}",
            data.session_id.as_deref().unwrap_or("-"),
            fresh.windows.len(),
            dash(size),
            dash(point.map(|(p, _)| p))
        ),
    );
    if let Some(id) = data.session_id.as_deref() {
        if note_claude_status(id, &data) {
            // The footer's threshold reads it at its next refresh; push one
            // now rather than wait for the next turn end.
            crate::emit_session_context_changed(app);
        }
    }
    let reading = if fresh.windows.is_empty() {
        fresh
    } else {
        let merged = merge_claude(read_shared("claude").as_ref(), fresh, now_ms());
        publish(app, &merged, false);
        merged
    };
    (200, serde_json::to_vec(&reading).unwrap_or_default())
}

// ---- Per-model caps ----------------------------------------------------------
//
// limits-model-cap-offers-another-model (Jon, 2026-12-11: "limits feature did
// not see fable limit coming nor offer to switch to opus"). The statusLine
// reports only the account's windows; a per-model cap shows up only in the
// API-error record that ends the turn. OpenCode's limit errors
// (`provider.free-limit`, a 429 with `retryAfterMs`) name no model, and
// Antigravity's `/usage` reports pools, not a hit, so neither yields a cap.
//
// A refusal for Claude's whole account ("You've hit your weekly limit") sets
// nothing here or in the reading, which then reads used up only at 100%. No
// such refusal is on record, so whether the statusLine gets there is unknown.

const CAPS_FILE: &str = "model-caps.json";

/// How long a cap whose reset couldn't be read stays shown: Claude's
/// per-model caps seen so far reset within a week, but an unread one is a
/// guess, so it lapses at the next five-hour mark rather than linger.
const UNREAD_CAP_TTL_MS: i64 = 5 * 3_600_000;

fn cap_live(cap: &ModelCap, now: i64) -> bool {
    match cap.resets_at_ms {
        Some(r) => r > now,
        None => cap.seen_at_ms + UNREAD_CAP_TTL_MS > now,
    }
}

fn read_caps_in(dir: &Path) -> Vec<ModelCap> {
    std::fs::read(dir.join(CAPS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// `caps` with lapsed ones dropped and `cap` in place of any for the same
/// provider and model. A repeat of a stored cap (the same reset) keeps the
/// stored one, so a second refusal doesn't rewrite the file.
fn upsert_cap(caps: &[ModelCap], cap: ModelCap, now: i64) -> Vec<ModelCap> {
    let same =
        |c: &ModelCap| c.provider == cap.provider && c.model.eq_ignore_ascii_case(&cap.model);
    let mut out: Vec<ModelCap> = caps.iter().filter(|c| cap_live(c, now)).cloned().collect();
    if out
        .iter()
        .any(|c| same(c) && c.resets_at_ms == cap.resets_at_ms)
    {
        return out;
    }
    out.retain(|c| !same(c));
    out.push(cap);
    out
}

fn store_cap_in(dir: &Path, cap: ModelCap, now: i64) -> Result<bool, String> {
    let caps = read_caps_in(dir);
    let next = upsert_cap(&caps, cap, now);
    if next == caps {
        return Ok(false);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {}", dir.display(), e))?;
    let body = serde_json::to_string(&next).map_err(|e| e.to_string())?;
    write_shared_json(&dir.join(CAPS_FILE), &body)?;
    Ok(true)
}

/// Each reading with its provider's live caps, and the model to offer.
fn attach_caps(mut p: ProviderLimits, caps: &[ModelCap], now: i64) -> ProviderLimits {
    p.model_caps = caps
        .iter()
        .filter(|c| c.provider == p.provider && cap_live(c, now))
        .map(|c| ModelCap {
            switch_to: model_switch_target(&c.provider, &c.model),
            ..c.clone()
        })
        .collect();
    p
}

fn note_model_cap<R: tauri::Runtime>(app: &AppHandle<R>, cap: ModelCap) {
    crate::append_bram_trace_line(
        app,
        "limits",
        &format!(
            "op=model-cap provider={} model={} resetsAtMs={}",
            cap.provider,
            cap.model
                .to_ascii_lowercase()
                .replace(char::is_whitespace, "_"),
            cap.resets_at_ms
                .map(|r| r.to_string())
                .unwrap_or_else(|| "-".into())
        ),
    );
    let Some(dir) = shared_dir() else {
        return;
    };
    match store_cap_in(&dir, cap, now_ms()) {
        Ok(true) => {
            if !WATCHING.load(Ordering::SeqCst) {
                let _ = app.emit("limits-changed", ());
            }
        }
        Ok(false) => {}
        Err(e) => crate::append_bram_trace_line(
            app,
            "limits",
            &format!(
                "op=model-cap-write-fail error={}",
                e.replace(char::is_whitespace, "_")
            ),
        ),
    }
}

/// The model Bram offers in place of a capped one, or `None` when there is
/// no one-line switch to send.
pub fn model_switch_target(provider: &str, capped: &str) -> Option<String> {
    match provider {
        // Claude Code's `/model <alias>` switches the session's model in one
        // line. Opus is the default model's alias; when Opus is the one
        // capped, Sonnet.
        "claude" => {
            let capped = capped.to_ascii_lowercase();
            ["opus", "sonnet"]
                .iter()
                .find(|a| !capped.contains(*a))
                .map(|a| a.to_string())
        }
        // Codex's `/model` opens an interactive picker (model, then reasoning
        // effort) and takes no model name; OpenCode's `/models` is a picker
        // too, and Antigravity's model is set in its own settings. None has a
        // line Bram can send, so their offer is the agent switch only.
        _ => None,
    }
}

/// The capped model a refusal names: "You've hit your Fable limit" names
/// Fable. Window words ("your weekly limit", "your usage limit") name no
/// model, so they don't count.
pub fn capped_model_from_text(text: &str) -> Option<String> {
    const NOT_MODELS: [&str; 12] = [
        "usage",
        "session",
        "weekly",
        "daily",
        "hourly",
        "monthly",
        "plan",
        "rate",
        "5-hour",
        "five-hour",
        "spend",
        "credit",
    ];
    let lower = text.to_ascii_lowercase();
    for lead in ["hit your ", "reached your "] {
        let Some(at) = lower.find(lead) else {
            continue;
        };
        let start = at + lead.len();
        let end = start + lower[start..].find(" limit")?;
        let name = text[start..end].trim();
        let bad = name.is_empty()
            || name.len() > 40
            || name
                .split_whitespace()
                .any(|w| NOT_MODELS.contains(&w.to_ascii_lowercase().as_str()));
        return (!bad).then(|| name.to_string());
    }
    None
}

/// A zone's standard UTC offset in hours and its daylight-saving rule. Bram
/// has no tz database (only the `time` crate), so this covers the zones a
/// reset is likely to name; any other zone leaves the reset unread.
fn zone_rule(zone: &str) -> Option<(i8, Dst)> {
    Some(match zone {
        "UTC" | "Etc/UTC" | "GMT" | "Etc/GMT" => (0, Dst::None),
        "America/Los_Angeles" => (-8, Dst::Us),
        "America/Denver" => (-7, Dst::Us),
        "America/Phoenix" => (-7, Dst::None),
        "America/Chicago" => (-6, Dst::Us),
        "America/New_York" => (-5, Dst::Us),
        "Europe/London" | "Europe/Dublin" | "Europe/Lisbon" => (0, Dst::Eu),
        "Europe/Paris" | "Europe/Berlin" | "Europe/Madrid" | "Europe/Rome" | "Europe/Amsterdam"
        | "Europe/Brussels" | "Europe/Stockholm" | "Europe/Zurich" => (1, Dst::Eu),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Dst {
    None,
    /// Second Sunday in March to first Sunday in November, at 2am local.
    Us,
    /// Last Sunday in March to last Sunday in October, at 01:00 UTC.
    Eu,
}

fn nth_sunday(year: i32, month: time::Month, n: u8) -> Option<time::Date> {
    let first = time::Date::from_calendar_date(year, month, 1).ok()?;
    let to_sunday = (7 - first.weekday().number_days_from_sunday()) % 7;
    first.checked_add(time::Duration::days((to_sunday + 7 * (n - 1)) as i64))
}

fn last_sunday(year: i32, month: time::Month) -> Option<time::Date> {
    let mut d = time::Date::from_calendar_date(year, month, month.length(year)).ok()?;
    while d.weekday() != time::Weekday::Sunday {
        d = d.previous_day()?;
    }
    Some(d)
}

/// Whether daylight time is in force at this local date and hour.
fn in_dst(rule: Dst, std: i8, date: time::Date, hour: u8) -> bool {
    let (start, end, start_hour, end_hour) = match rule {
        Dst::None => return false,
        Dst::Us => (
            nth_sunday(date.year(), time::Month::March, 2),
            nth_sunday(date.year(), time::Month::November, 1),
            2,
            2,
        ),
        Dst::Eu => (
            last_sunday(date.year(), time::Month::March),
            last_sunday(date.year(), time::Month::October),
            (1 + std) as u8,
            (2 + std) as u8,
        ),
    };
    let (Some(start), Some(end)) = (start, end) else {
        return false;
    };
    (date > start || (date == start && hour >= start_hour))
        && (date < end || (date == end && hour < end_hour))
}

fn zone_offset_hours(std: i8, rule: Dst, date: time::Date, hour: u8) -> i8 {
    std + i8::from(in_dst(rule, std, date, hour))
}

/// "5am", "5:30pm", "17:00" as a 24-hour hour and minute.
fn parse_clock(text: &str) -> Option<(u8, u8)> {
    let t = text.to_ascii_lowercase();
    let (digits, meridiem) = if let Some(d) = t.strip_suffix("am") {
        (d, Some(false))
    } else if let Some(d) = t.strip_suffix("pm") {
        (d, Some(true))
    } else {
        (t.as_str(), None)
    };
    let (h, m) = match digits.split_once(':') {
        Some((h, m)) => (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?),
        None => (digits.parse::<u8>().ok()?, 0),
    };
    if m > 59 {
        return None;
    }
    let hour = match meridiem {
        Some(pm) if (1..=12).contains(&h) => (h % 12) + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if h <= 23 => h,
        None => return None,
    };
    Some((hour, m))
}

fn month_of(word: &str) -> Option<time::Month> {
    use time::Month::*;
    if word.len() < 3 || !word.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(match &word[..3].to_ascii_lowercase()[..] {
        "jan" => January,
        "feb" => February,
        "mar" => March,
        "apr" => April,
        "may" => May,
        "jun" => June,
        "jul" => July,
        "aug" => August,
        "sep" => September,
        "oct" => October,
        "nov" => November,
        "dec" => December,
        _ => return None,
    })
}

/// The reset in a refusal's text, "resets Dec 13 at 5am
/// (America/Los_Angeles)" or "resets 5am (UTC)", as epoch ms. A date without
/// a year is the next such date after `seen_ms`; a time without a date, the
/// next such time. `None` when the zone isn't named or known, or the text
/// doesn't read.
pub fn parse_reset_text(line: &str, seen_ms: i64) -> Option<i64> {
    let at = line.to_ascii_lowercase().find("resets ")?;
    let rest = &line[at + "resets ".len()..];
    let open = rest.find('(')?;
    let close = open + rest[open..].find(')')?;
    let (std, rule) = zone_rule(rest[open + 1..close].trim())?;
    let words: Vec<&str> = rest[..open]
        .split_whitespace()
        .map(|w| w.trim_end_matches(','))
        .filter(|w| !w.is_empty())
        .collect();
    let (date_given, clock_words) = match words.first().and_then(|w| month_of(w)) {
        Some(month) => {
            let day: u8 = words.get(1)?.parse().ok()?;
            (Some((month, day)), &words[2..])
        }
        None => (None, &words[..]),
    };
    let clock: String = clock_words
        .iter()
        .filter(|w| !w.eq_ignore_ascii_case("at"))
        .copied()
        .collect();
    let (hour, minute) = parse_clock(&clock)?;
    let at_local = |date: time::Date| -> Option<i64> {
        let off = zone_offset_hours(std, rule, date, hour);
        let local = time::PrimitiveDateTime::new(date, time::Time::from_hms(hour, minute, 0).ok()?);
        let utc = local.assume_offset(time::UtcOffset::from_hms(off, 0, 0).ok()?);
        Some((utc.unix_timestamp_nanos() / 1_000_000) as i64)
    };
    let seen_utc =
        time::OffsetDateTime::from_unix_timestamp_nanos(seen_ms as i128 * 1_000_000).ok()?;
    let seen_std = seen_utc.checked_add(time::Duration::hours(std as i64))?;
    let seen_local = if in_dst(rule, std, seen_std.date(), seen_std.hour()) {
        seen_std.checked_add(time::Duration::hours(1))?
    } else {
        seen_std
    };
    match date_given {
        Some((month, day)) => {
            let year = seen_local.year();
            let this = at_local(time::Date::from_calendar_date(year, month, day).ok()?)?;
            if this > seen_ms {
                return Some(this);
            }
            at_local(time::Date::from_calendar_date(year + 1, month, day).ok()?)
        }
        None => {
            let today = seen_local.date();
            let this = at_local(today)?;
            if this > seen_ms {
                return Some(this);
            }
            at_local(today.next_day()?)
        }
    }
}

/// The cap a Claude API-error record reports, if it is a per-model cap:
/// `apiError: "usage_limit_reached"` or the "You've hit your <Model> limit"
/// text, naming a model. The reset comes from the record's structured
/// `apiErrorParams.rate_limit_info.resetsAt` (epoch seconds) when present,
/// else from the text.
pub fn claude_model_cap(entry: &serde_json::Value, now: i64) -> Option<ModelCap> {
    let line = entry
        .pointer("/apiErrorParams/plan_limit_line")
        .and_then(|x| x.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| crate::claude_record_text(entry));
    let model = capped_model_from_text(&line)?;
    let seen_at_ms = entry
        .get("timestamp")
        .and_then(|x| x.as_str())
        .and_then(crate::parse_iso_to_epoch_ms)
        .unwrap_or(now);
    let structured = entry
        .pointer("/apiErrorParams/rate_limit_info/resetsAt")
        .or_else(|| entry.pointer("/quotaLimits/resetsAt"))
        .and_then(|x| x.as_f64())
        .map(epoch_to_ms)
        .filter(|r| *r > 0);
    Some(ModelCap {
        provider: "claude".into(),
        model,
        resets_at_ms: structured.or_else(|| parse_reset_text(&line, seen_at_ms)),
        seen_at_ms,
        switch_to: None,
    })
}

/// A Claude turn ended on an API-error record: store the cap it reports.
pub fn claude_api_error_record<R: tauri::Runtime>(app: &AppHandle<R>, entry: &serde_json::Value) {
    if let Some(cap) = claude_model_cap(entry, now_ms()) {
        note_model_cap(app, cap);
    }
}

// ---- A pane-sent model switch is not a reject ----------------------------------
//
// The `/model` picker's close reads as a menu dismissal, which invalidates a
// live Worklist grant (`auth-record op=invalidate reason=pty-menu-user-reject`,
// 2026-12-11 09:18:46Z). A `/model <name>` the pane sends marks the close as
// expected, once, for a minute.

const MODEL_SWITCH_EXPECT_MS: i64 = 60_000;
static MODEL_SWITCH_SENT_MS: AtomicI64 = AtomicI64::new(0);

/// The model a turn's text switches to, when the text is `/model <name>`.
pub fn model_switch_command(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/model ")?.trim();
    (!rest.is_empty() && !rest.contains(char::is_whitespace)).then_some(rest)
}

pub fn note_model_switch_sent(now: i64) {
    MODEL_SWITCH_SENT_MS.store(now, Ordering::SeqCst);
}

/// Whether an invalidation for `reason` is the expected close of a model
/// switch sent at `sent_ms`: only a menu dismissal, only within the window.
pub fn model_switch_skips_invalidation(reason: &str, sent_ms: i64, now: i64) -> bool {
    reason.starts_with("pty-menu")
        && sent_ms > 0
        && now >= sent_ms
        && now - sent_ms <= MODEL_SWITCH_EXPECT_MS
}

/// Consume the expectation when it covers this invalidation.
pub fn take_model_switch_expectation(reason: &str, now: i64) -> bool {
    let sent = MODEL_SWITCH_SENT_MS.load(Ordering::SeqCst);
    model_switch_skips_invalidation(reason, sent, now)
        && MODEL_SWITCH_SENT_MS
            .compare_exchange(sent, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
}

#[path = "limits_tests.rs"]
#[cfg(test)]
mod tests;

#[cfg(test)]
mod antigravity_refresh_tests {
    use super::*;

    #[test]
    fn duration_parser_reads_compact_resets_and_rejects_prose() {
        assert_eq!(
            parse_agy_resets_in_ms("Individual quota reached. Resets in 2h34m51s."),
            Some((2 * 3600 + 34 * 60 + 51) * 1000)
        );
        assert_eq!(
            parse_agy_resets_in_ms(
                "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 125h7m40s."
            ),
            Some((125 * 3600 + 7 * 60 + 40) * 1000)
        );
        assert_eq!(
            parse_agy_resets_in_ms("resets in 7m40s"),
            Some((7 * 60 + 40) * 1000)
        );
        assert_eq!(parse_agy_resets_in_ms("RESETS IN 45S"), Some(45_000));
        assert_eq!(
            parse_agy_resets_in_ms("Resets in 2h30m"),
            Some((2 * 3600 + 30 * 60) * 1000)
        );
        assert_eq!(parse_agy_resets_in_ms("Resets in 1h5s"), Some(3605 * 1000));
        assert_eq!(
            parse_agy_resets_in_ms("Resets in 3h"),
            Some(3 * 3600 * 1000)
        );

        // agy's description wording must NOT be parsed.
        assert_eq!(parse_agy_resets_in_ms("1 hour, 39 minutes"), None);
        assert_eq!(
            parse_agy_resets_in_ms("Individual quota reached. Resets in 1 hour, 39 minutes."),
            None
        );
        assert_eq!(parse_agy_resets_in_ms("Resets in 1hour"), None);
        assert_eq!(parse_agy_resets_in_ms("Resets in 5s2m"), None);
        assert_eq!(parse_agy_resets_in_ms("Resets in"), None);
        assert_eq!(parse_agy_resets_in_ms("Resets into 5s"), None);
    }

    #[test]
    fn quota_error_writes_limited_and_fresh_windows_clear_it() {
        let dir = std::env::temp_dir().join(format!(
            "bram-agy-quota-err-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let now = 1_700_000_000_000;
        let quota_msg = "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h34m51s.";

        // Non-quota and prose-duration errors do not produce a `limited` reading.
        assert!(
            antigravity_reading_for_error(None, "Connection failed. Resets in 10s.", now).is_none()
        );
        assert!(antigravity_reading_for_error(None, "(no message)", now).is_none());
        assert!(antigravity_reading_for_error(
            None,
            "Individual quota reached. Resets in 1 hour, 39 minutes.",
            now
        )
        .is_none());
        assert!(read_shared_in(&dir, "antigravity").is_none());

        // Quota error writes `limited` immediately.
        let reading = antigravity_reading_for_error(None, quota_msg, now).expect("quota error");
        assert!(write_shared_in(&dir, &reading, true).unwrap());
        let stored = read_shared_in(&dir, "antigravity").unwrap();
        let expected_reset = now + (2 * 3600 + 34 * 60 + 51) * 1000;
        assert_eq!(
            stored.limited,
            Some(Limited {
                resets_at_ms: expected_reset,
                message: quota_msg.to_string(),
                ..Default::default()
            })
        );
        assert!(settle(stored.clone(), now + 1_000).limited.is_some());
        assert!(settle(stored, expected_reset).limited.is_none());

        // Subsequent `agy /usage` success with fresh windows replaces/clears `limited`.
        let fresh = ProviderLimits {
            provider: "antigravity".into(),
            as_of_ms: Some(now + 3_000),
            windows: vec![window(
                "weekly".into(),
                Some("Gemini Models".into()),
                None,
                25.0,
                Some(now + 86_400_000),
            )],
            ..Default::default()
        };
        assert!(write_shared_in(&dir, &fresh, true).unwrap());
        let after = read_shared_in(&dir, "antigravity").unwrap();
        assert_eq!(after.limited, None);
        assert_eq!(after.windows.len(), 1);
        assert!(settle(after, now + 3_000).limited.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn turn_end_refresh_skips_when_run_is_already_busy() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Arc;

        static TEST_RUNNING: AtomicBool = AtomicBool::new(false);

        let held = begin_agy_run_with(&TEST_RUNNING).expect("initial claim free");
        let ran = Arc::new(AtomicUsize::new(0));
        let ran_in_skip = ran.clone();
        assert!(
            !try_spawn_agy_run_with(&TEST_RUNNING, move || {
                ran_in_skip.fetch_add(1, Ordering::SeqCst);
            }),
            "must skip when a run is already held"
        );
        assert_eq!(ran.load(Ordering::SeqCst), 0);

        // Releasing the claim allows the next refresh to run and release on completion.
        drop(held);
        let ran_after = ran.clone();
        assert!(try_spawn_agy_run_with(&TEST_RUNNING, move || {
            ran_after.fetch_add(1, Ordering::SeqCst);
        }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while (ran.load(Ordering::SeqCst) == 0 || TEST_RUNNING.load(Ordering::SeqCst))
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert!(begin_agy_run_with(&TEST_RUNNING).is_some());
    }

    #[test]
    fn multi_pool_settle_only_limits_provider_when_all_pools_exhausted() {
        let now = 1_700_000_000_000;
        let one_pool_exhausted = ProviderLimits {
            provider: "antigravity".into(),
            as_of_ms: Some(now),
            windows: vec![
                window(
                    "weekly".into(),
                    Some("Gemini Models".into()),
                    None,
                    27.0,
                    Some(now + 600_000),
                ),
                window(
                    "5h".into(),
                    Some("Gemini Models".into()),
                    None,
                    7.0,
                    Some(now + 300_000),
                ),
                window(
                    "weekly".into(),
                    Some("Claude and GPT models".into()),
                    None,
                    50.0,
                    Some(now + 600_000),
                ),
                window(
                    "5h".into(),
                    Some("Claude and GPT models".into()),
                    None,
                    100.0,
                    Some(now + 120_000),
                ),
            ],
            ..Default::default()
        };
        assert!(
            settle(one_pool_exhausted.clone(), now).limited.is_none(),
            "one exhausted pool must not mark all of Antigravity limited"
        );

        let mut all_exhausted = one_pool_exhausted;
        all_exhausted.windows[1].used_percent = 100.0;
        let limited = settle(all_exhausted, now)
            .limited
            .expect("all pools exhausted marks provider limited");
        assert_eq!(limited.resets_at_ms, now + 120_000);
    }
}
