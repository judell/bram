//! Read-only provider quota readings for the Limits pane.
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub providers: Vec<ProviderLimits>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLimits {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<i64>,
    pub windows: Vec<LimitWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited: Option<Limited>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_reached_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u64>,
    pub used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    pub reset_passed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limited {
    pub resets_at_ms: i64,
    pub message: String,
}

#[derive(Deserialize)]
struct ClaudeStatus {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    rate_limits: Option<ClaudeRateLimits>,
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
    #[serde(default)]
    resets_at: Option<String>,
}

static CLAUDE: OnceLock<Mutex<Option<ProviderLimits>>> = OnceLock::new();
static ANTY: OnceLock<Mutex<Option<ProviderLimits>>> = OnceLock::new();

fn now_ms() -> i64 {
    crate::unix_now_ms()
}

fn reset_passed(reset: Option<i64>) -> bool {
    reset.is_some_and(|r| r <= now_ms())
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
        resets_at_ms: reset,
        reset_passed: reset_passed(reset),
    }
}

fn codex() -> ProviderLimits {
    let mut paths = Vec::new();
    if let Some(home) = crate::home_dir() {
        let base = std::env::var_os("CODEX_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        let _ = crate::collect_codex_session_paths(&base.join("sessions"), &mut paths);
    }
    paths.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut snapshot = None;
    for path in paths.iter().rev() {
        let Ok(contents) = std::fs::read_to_string(path) else {
            continue;
        };
        for line in contents.lines().rev() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if let Some(limits) = v.pointer("/payload/rate_limits") {
                let at = v
                    .pointer("/payload/message/timestamp")
                    .and_then(|x| x.as_str())
                    .and_then(parse_iso_ms)
                    .or_else(|| {
                        v.pointer("/timestamp")
                            .and_then(|x| x.as_str())
                            .and_then(parse_iso_ms)
                    });
                snapshot = Some((limits.clone(), v, at));
                break;
            }
        }
        if snapshot.is_some() {
            break;
        }
    }
    let mut out = ProviderLimits {
        provider: "codex".into(),
        source: "latest Codex rollout".into(),
        ..Default::default()
    };
    if let Some((v, payload, at)) = snapshot {
        out.as_of_ms = at;
        out.plan = v
            .get("plan_type")
            .and_then(|x| x.as_str())
            .map(str::to_owned)
            .or_else(|| {
                payload
                    .pointer("/info/plan_type")
                    .and_then(|x| x.as_str())
                    .map(str::to_owned)
            });
        out.rate_limit_reached_type = v
            .get("rate_limit_reached_type")
            .and_then(|x| x.as_str())
            .map(str::to_owned);
        out.limit_id = v
            .get("limit_id")
            .and_then(|x| x.as_str())
            .map(str::to_owned);
        out.credits = v.get("credits").cloned();
        for slot in ["primary", "secondary"] {
            let Some(w) = v.get(slot) else { continue };
            let used = w.get("used_percent").and_then(|x| x.as_f64());
            let minutes = w.get("window_minutes").and_then(|x| x.as_u64());
            if let Some(used) = used {
                let label = minutes
                    .map(crate::token_accounting::quota_window_label)
                    .unwrap_or_else(|| slot.into());
                let reset = w
                    .get("resets_at")
                    .and_then(|x| x.as_i64())
                    .map(|s| s.saturating_mul(1000));
                out.windows
                    .push(window(label, Some(slot.into()), minutes, used, reset));
            }
        }
    } else {
        out.unavailable = Some("No Codex rate limit reading found in local rollouts".into());
    }
    out
}

fn parse_iso_ms(s: &str) -> Option<i64> {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(|t| t.unix_timestamp_nanos() as i64 / 1_000_000)
}

fn claude_reading(data: &ClaudeStatus) -> ProviderLimits {
    let mut out = ProviderLimits {
        provider: "claude".into(),
        source: "Claude Code statusLine".into(),
        session_id: data.session_id.clone(),
        as_of_ms: Some(now_ms()),
        ..Default::default()
    };
    if let Some(r) = &data.rate_limits {
        for (name, minutes, w) in [("5h", 300, &r.five_hour), ("weekly", 10080, &r.seven_day)] {
            if let Some(w) = w {
                if let Some(used) = w.used_percentage {
                    let reset = w.resets_at.as_deref().and_then(parse_iso_ms);
                    out.windows
                        .push(window(name.into(), None, Some(minutes), used, reset));
                }
            }
        }
    }
    out
}

fn opencode() -> ProviderLimits {
    let mut out = ProviderLimits {
        provider: "opencode".into(),
        source: "OpenCode error database".into(),
        ..Default::default()
    };
    let Some(conn) = crate::opencode_open_db() else {
        out.unavailable = Some("OpenCode database not found".into());
        return out;
    };
    let rows = conn.prepare(
        "SELECT time_created, data FROM session_message WHERE type='assistant' ORDER BY time_created DESC LIMIT 1000",
    );
    let Ok(mut stmt) = rows else {
        out.unavailable = Some("No OpenCode limit error found".into());
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))) else {
        out.unavailable = Some("No OpenCode limit error found".into());
        return out;
    };
    let hit = rows.flatten().find_map(|(created, data)| {
        let value = serde_json::from_str::<serde_json::Value>(&data).ok()?;
        open_code_limit(&value).map(|retry| (created, retry))
    });
    if let Some((created, retry)) = hit {
        out.as_of_ms = Some(created);
        out.limited = Some(Limited {
            resets_at_ms: created.saturating_add(retry),
            message: "OpenCode reported a provider limit".into(),
        });
    } else {
        out.unavailable =
            Some("OpenCode reports its free-model limit only after a limit is hit".into());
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
                .and_then(parse_iso_ms);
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

fn antigravity<R: tauri::Runtime>(app: &AppHandle<R>, refresh: bool) -> ProviderLimits {
    let cache = ANTY.get_or_init(|| Mutex::new(None));
    if !refresh {
        if let Ok(g) = cache.lock() {
            if let Some(v) = g.as_ref() {
                return v.clone();
            }
        }
    }
    let mut out = ProviderLimits {
        provider: "antigravity".into(),
        source: "agy /usage".into(),
        as_of_ms: Some(now_ms()),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let child = std::process::Command::new("agy")
        .args(["-p", "/usage", "--output-format", "json"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn();
    let output = match child {
        Ok(mut child) => loop {
            match child.try_wait() {
                Ok(Some(_)) => break child.wait_with_output(),
                Ok(None) if started.elapsed() < std::time::Duration::from_secs(30) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "agy /usage timed out",
                    ));
                }
                Err(e) => break Err(e),
            }
        },
        Err(e) => Err(e),
    };
    match output {
        Ok(o) if o.status.success() => match serde_json::from_slice::<serde_json::Value>(&o.stdout)
        {
            Ok(v) => {
                out.windows = antigravity_windows(&v);
                if out.windows.is_empty() {
                    out.unavailable = Some("agy returned no usage buckets".into());
                }
            }
            Err(_) => out.unavailable = Some("agy returned invalid usage JSON".into()),
        },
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
            "op={} provider=antigravity",
            if out.unavailable.is_some() {
                "agy-fail"
            } else {
                "agy-run"
            }
        ),
    );
    if let Ok(mut g) = cache.lock() {
        *g = Some(out.clone());
    }
    out
}

fn readings<R: tauri::Runtime>(app: &AppHandle<R>, refresh_antigravity: bool) -> Limits {
    let claude = CLAUDE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_else(|| ProviderLimits {
            provider: "claude".into(),
            source: "Claude Code statusLine".into(),
            windows: vec![],
            unavailable: Some("No reading yet; waiting for Claude's next reply".into()),
            ..Default::default()
        });
    Limits {
        providers: vec![
            codex(),
            claude,
            antigravity(app, refresh_antigravity),
            opencode(),
        ],
    }
}

pub fn get_route<R: tauri::Runtime>(app: &AppHandle<R>, query: &str) -> Vec<u8> {
    let refresh = query.split('&').any(|p| p == "refresh=antigravity");
    let previous = ANTY
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let result = readings(app, refresh);
    let current = ANTY
        .get()
        .and_then(|m| m.lock().ok().and_then(|g| g.clone()));
    let changed = match (&previous, &current) {
        (None, Some(_)) => true,
        (Some(a), Some(b)) => a.windows != b.windows || a.unavailable != b.unavailable,
        _ => false,
    };
    if changed {
        let _ = app.emit("limits-changed", ());
    }
    crate::append_bram_trace_line(app, "limits", "op=read");
    serde_json::to_vec(&result).unwrap_or_else(|_| b"{\"providers\":[]}".to_vec())
}

pub fn claude_post<R: tauri::Runtime>(app: &AppHandle<R>, body: &[u8]) -> (u16, Vec<u8>) {
    let Ok(data) = serde_json::from_slice::<ClaudeStatus>(body) else {
        return (400, b"{\"error\":\"invalid statusLine JSON\"}".to_vec());
    };
    let reading = claude_reading(&data);
    if let Ok(mut g) = CLAUDE.get_or_init(|| Mutex::new(None)).lock() {
        *g = Some(reading.clone());
    }
    if let Some(id) = data.session_id {
        crate::append_bram_trace_line(
            app,
            "limits",
            &format!("op=claude-post provider=claude session={}", id),
        );
    }
    let _ = app.emit("limits-changed", ());
    (200, serde_json::to_vec(&reading).unwrap_or_default())
}

#[path = "limits_tests.rs"]
#[cfg(test)]
mod tests;
