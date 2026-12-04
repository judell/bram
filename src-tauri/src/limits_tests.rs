use super::*;

#[test]
fn codex_quota_windows_are_labeled_by_duration() {
    assert_eq!(crate::token_accounting::quota_window_label(300), "5h");
    assert_eq!(
        crate::token_accounting::quota_window_label(10_080),
        "weekly"
    );
    assert_eq!(
        crate::token_accounting::quota_window_label(43_200),
        "monthly"
    );
    assert_eq!(crate::token_accounting::quota_window_label(120), "120m");
}

#[test]
fn claude_statusline_maps_both_windows_and_resets() {
    let input = br#"{"session_id":"s1","rate_limits":{"five_hour":{"used_percentage":25.0,"resets_at":"2026-12-02T23:00:00Z"},"seven_day":{"used_percentage":50.0,"resets_at":"2026-12-08T23:00:00Z"}}}"#;
    let data: ClaudeStatus = serde_json::from_slice(input).unwrap();
    let result = claude_reading(&data);
    assert_eq!(result.windows.len(), 2);
    assert_eq!(result.windows[0].label, "5h");
    assert_eq!(result.windows[0].used_percent, 25.0);
    assert_eq!(result.windows[1].label, "weekly");
    assert!(result.windows[0].resets_at_ms.is_some());
}

#[test]
fn public_types_serialize_in_camel_case() {
    let result = Limits {
        providers: vec![ProviderLimits {
            provider: "codex".into(),
            source: "rollout".into(),
            as_of_ms: Some(10),
            windows: vec![window(
                "monthly".into(),
                None,
                Some(43_200),
                63.0,
                Some(now_ms() + 60_000),
            )],
            ..Default::default()
        }],
    };
    let value: serde_json::Value =
        serde_json::from_slice(&serde_json::to_vec(&result).unwrap()).unwrap();
    assert_eq!(value["providers"][0]["asOfMs"], 10);
    assert_eq!(value["providers"][0]["windows"][0]["windowMinutes"], 43_200);
    assert_eq!(value["providers"][0]["windows"][0]["resetPassed"], false);
}

#[test]
fn antigravity_usage_json_maps_remaining_fraction_and_reset() {
    let fixture = serde_json::json!({"command":{"data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-09T22:53:43Z"}]}]}}});
    let windows = antigravity_windows(&fixture);
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].label, "weekly");
    assert_eq!(windows[0].group.as_deref(), Some("Gemini Models"));
    assert_eq!(windows[0].used_percent, 25.0);
    assert!(windows[0].resets_at_ms.is_some());
}

#[test]
fn opencode_limit_errors_produce_retry_duration() {
    let fixture = serde_json::json!({"error":{"type":"provider.free-limit","status":429,"retryAfterMs":3600000}});
    assert_eq!(open_code_limit(&fixture), Some(3_600_000));
    let ordinary =
        serde_json::json!({"error":{"type":"provider.error","status":500,"retryAfterMs":3600000}});
    assert_eq!(open_code_limit(&ordinary), None);
}

#[test]
fn a_used_up_window_marks_the_provider_limited_until_its_last_reset() {
    let now = 1_000_000;
    let p = ProviderLimits {
        provider: "claude".into(),
        windows: vec![
            LimitWindow {
                label: "5h".into(),
                used_percent: 100.0,
                resets_at_ms: Some(now + 60_000),
                ..Default::default()
            },
            LimitWindow {
                label: "weekly".into(),
                used_percent: 100.0,
                resets_at_ms: Some(now + 600_000),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let limited = settle(p.clone(), now).limited.unwrap();
    assert_eq!(limited.resets_at_ms, now + 600_000);
    assert_eq!(limited.message, "weekly limit used up");
    // After every used-up window resets, the provider is no longer limited.
    let later = settle(p, now + 700_000);
    assert!(later.limited.is_none());
    assert!(later.windows.iter().all(|w| w.reset_passed));
}

#[test]
fn an_expired_opencode_limit_is_not_shown_as_limited() {
    let live = opencode_from_hit(Some((1_000, 3_600_000)), 2_000, None);
    assert_eq!(live.limited.unwrap().resets_at_ms, 3_601_000);
    let over = opencode_from_hit(Some((1_000, 3_600_000)), 3_601_000, None);
    assert!(over.limited.is_none());
    assert!(over.unavailable.is_some());
}

#[test]
fn shared_readings_are_rewritten_on_change_or_once_a_minute() {
    let dir = std::env::temp_dir().join(format!("bram-limits-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut r = ProviderLimits {
        provider: "claude".into(),
        as_of_ms: Some(1_000),
        windows: vec![LimitWindow {
            label: "5h".into(),
            used_percent: 10.0,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(write_shared_in(&dir, &r, false).unwrap());
    assert_eq!(read_shared_in(&dir, "claude").unwrap(), r);
    r.as_of_ms = Some(30_000);
    assert!(
        !write_shared_in(&dir, &r, false).unwrap(),
        "same content, fresh"
    );
    r.windows[0].used_percent = 11.0;
    assert!(write_shared_in(&dir, &r, false).unwrap(), "content changed");
    r.as_of_ms = Some(30_000 + SHARED_RESTAMP_MS);
    assert!(write_shared_in(&dir, &r, false).unwrap(), "stale as-of");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claude_statusline_accepts_the_documented_payload_shape() {
    // The shape docs.claude.com documents, trimmed to the fields that matter
    // here: `resets_at` is Unix epoch **seconds**, and the payload also
    // carries model, workspace, cost, context_window, prompt_cache and an
    // optional `spend_limit`, none of which may break parsing. Typed as a
    // string, `resets_at` rejected this whole payload with a 400, which is
    // why no claude.json ever appeared.
    let input = br#"{"cwd":"/tmp/project","session_id":"s1","session_name":"Limits work","transcript_path":"/tmp/t.jsonl","version":"2.1.90","model":{"id":"claude-opus-5-5","display_name":"Opus"},"workspace":{"current_dir":"/tmp/project","project_dir":"/tmp/project","added_dirs":[]},"cost":{"total_cost_usd":0.01234,"total_duration_ms":45000,"total_api_duration_ms":2300,"total_lines_added":1,"total_lines_removed":0},"context_window":{"total_input_tokens":15500,"total_output_tokens":1200,"context_window_size":200000,"used_percentage":8,"remaining_percentage":92},"exceeds_200k_tokens":false,"prompt_cache":{"warm":true,"ttl":"5m","expires_at":1738429200,"hit_ratio":0.91},"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":1738425600},"seven_day":{"used_percentage":41.2,"resets_at":1738857600},"spend_limit":{"used_percentage":62.8,"resets_at":1740787200,"used_usd":314.12,"limit_usd":500,"period":"monthly"}},"vim":{"mode":"NORMAL"}}"#;
    let data: ClaudeStatus = serde_json::from_slice(input).unwrap();
    let result = claude_reading(&data);
    assert_eq!(result.windows.len(), 2);
    assert_eq!(result.windows[0].label, "5h");
    assert_eq!(result.windows[0].used_percent, 23.5);
    assert_eq!(result.windows[0].resets_at_ms, Some(1_738_425_600_000));
    assert_eq!(result.windows[1].label, "weekly");
    assert_eq!(result.windows[1].resets_at_ms, Some(1_738_857_600_000));
}

#[test]
fn claude_statusline_accepts_millisecond_and_decimal_epoch_resets() {
    let millis =
        br#"{"rate_limits":{"five_hour":{"used_percentage":1.0,"resets_at":1738425600000}}}"#;
    let data: ClaudeStatus = serde_json::from_slice(millis).unwrap();
    assert_eq!(
        claude_reading(&data).windows[0].resets_at_ms,
        Some(1_738_425_600_000)
    );
    let decimal =
        br#"{"rate_limits":{"five_hour":{"used_percentage":1.0,"resets_at":1738425600.5}}}"#;
    let data: ClaudeStatus = serde_json::from_slice(decimal).unwrap();
    assert_eq!(
        claude_reading(&data).windows[0].resets_at_ms,
        Some(1_738_425_600_500)
    );
}

#[test]
fn concurrent_writers_leave_one_valid_reading() {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    let dir = std::env::temp_dir().join(format!("bram-limits-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("claude.json");
    let torn = Arc::new(AtomicUsize::new(0));
    let stopping = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (torn_in, stopping_in, read_path) = (torn.clone(), stopping.clone(), path.clone());
    let reader = std::thread::spawn(move || {
        while !stopping_in.load(Ordering::SeqCst) {
            if let Ok(bytes) = std::fs::read(&read_path) {
                if serde_json::from_slice::<ProviderLimits>(&bytes).is_err() {
                    torn_in.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    });
    let writers: Vec<_> = (0..8)
        .map(|i| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let reading = ProviderLimits {
                    provider: "claude".into(),
                    as_of_ms: Some(i),
                    windows: vec![LimitWindow {
                        label: "5h".into(),
                        used_percent: i as f64,
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                for _ in 0..25 {
                    write_shared_in(&dir, &reading, true).unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    stopping.store(true, Ordering::SeqCst);
    reader.join().unwrap();
    assert!(read_shared_in(&dir, "claude").is_some());
    assert_eq!(torn.load(Ordering::SeqCst), 0, "no reader saw torn bytes");
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temp files are renamed: {leftovers:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_settled_write_signals_the_watcher_once() {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    let dir = std::env::temp_dir().join(format!("bram-limits-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Attach before writing so the event can't be missed.
    let (watcher, events) = attach_watcher(&dir).expect("watch the store folder");
    let stop = Arc::new(AtomicBool::new(false));
    let hits = Arc::new(AtomicUsize::new(0));
    let (stop_in, hits_in) = (stop.clone(), hits.clone());
    let pump = std::thread::spawn(move || {
        pump_settled(&events, &stop_in, || {
            hits_in.fetch_add(1, Ordering::SeqCst);
        })
    });
    let reading = ProviderLimits {
        provider: "claude".into(),
        as_of_ms: Some(1_000),
        windows: vec![LimitWindow {
            label: "5h".into(),
            used_percent: 10.0,
            ..Default::default()
        }],
        ..Default::default()
    };
    write_shared_in(&dir, &reading, true).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while hits.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Well past the settle window: one write must not signal twice.
    std::thread::sleep(std::time::Duration::from_millis(700));
    let seen = hits.load(Ordering::SeqCst);
    stop.store(true, Ordering::SeqCst);
    let _ = pump.join();
    drop(watcher);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(seen, 1, "one write, one limits-changed");
}

#[test]
fn codex_rollout_reading_takes_the_last_rate_limits_line() {
    let text = concat!(
        r#"{"timestamp":"2026-12-02T20:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":10.0,"window_minutes":300,"resets_at":1798844574},"plan_type":"plus"}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-02T23:57:18.509Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":23.0,"window_minutes":43200,"resets_at":1798844574},"secondary":null,"plan_type":"free","rate_limit_reached_type":null}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-02T23:58:00Z","type":"response_item","payload":{"type":"message"}}"#,
    );
    let r = codex_reading_from_text(text).unwrap();
    assert_eq!(r.plan.as_deref(), Some("free"));
    assert_eq!(r.windows.len(), 1);
    assert_eq!(r.windows[0].label, "monthly");
    assert_eq!(r.windows[0].used_percent, 23.0);
    assert_eq!(r.windows[0].resets_at_ms, Some(1_798_844_574_000));
    assert!(r.as_of_ms.is_some());
}
