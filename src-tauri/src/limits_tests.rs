use super::*;

fn codex_reading_from_text(text: &str) -> Option<ProviderLimits> {
    codex_join([codex_scan_text(text)].iter())
}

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
fn public_types_serialize_in_camel_case() {
    let result = Limits {
        providers: vec![ProviderLimits {
            provider: "codex".into(),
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
        switch_order: vec![SwitchCandidate {
            provider: "codex".into(),
            reason: SwitchReason::PairedHere,
        }],
    };
    let value: serde_json::Value =
        serde_json::from_slice(&serde_json::to_vec(&result).unwrap()).unwrap();
    assert_eq!(value["providers"][0]["asOfMs"], 10);
    assert_eq!(value["switchOrder"][0]["provider"], "codex");
    assert_eq!(value["switchOrder"][0]["reason"], "pairedHere");
    assert_eq!(value["providers"][0]["windows"][0]["windowMinutes"], 43_200);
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
}

fn opencode_free_hit() -> serde_json::Value {
    // The stored message from 2026-12-20, trimmed.
    serde_json::json!({
        "model": {"id": "deepseek-v4.1-flash-free", "providerID": "opencode", "variant": "default"},
        "finish": "error",
        "error": {"type": "provider.free-limit", "status": 429, "retryAfterMs": 3_600_000}
    })
}

#[test]
fn an_expired_opencode_limit_is_not_shown_as_limited() {
    let hit = opencode_hit(1_000, &opencode_free_hit());
    let live = opencode_from_hit(hit.clone(), 2_000, None);
    assert_eq!(live.limited.unwrap().resets_at_ms, 3_601_000);
    let over = opencode_from_hit(hit, 3_601_000, None);
    assert!(over.limited.is_none());
    assert!(over.unavailable.is_some());
}

// scope-opencode-usage-limits
#[test]
fn an_opencode_limit_names_the_model_and_what_it_covers() {
    let free = opencode_from_hit(opencode_hit(1_000, &opencode_free_hit()), 2_000, None)
        .limited
        .unwrap();
    assert_eq!(free.scope, Some(LimitScope::Free));
    assert_eq!(free.model.as_deref(), Some("deepseek-v4.1-flash-free"));
    assert_eq!(
        serde_json::to_value(&free).unwrap(),
        serde_json::json!({
            "resetsAtMs": 3_601_000,
            "message": "Free usage limit reached on deepseek-v4.1-flash-free",
            "scope": "free",
            "model": "deepseek-v4.1-flash-free"
        })
    );
    // A paid model's own 429 covers that model.
    let paid = serde_json::json!({
        "model": {"id": "gpt-6.2-astra", "providerID": "openai"},
        "error": {"type": "provider.quota", "status": 429, "retryAfterMs": 60_000}
    });
    let paid = opencode_hit(1_000, &paid).unwrap();
    assert_eq!(paid.scope, LimitScope::Model);
    // No model on the record: the limit is reported without a claim about scope.
    let bare = serde_json::json!({"error": {"status": 429, "retryAfterMs": 60_000}});
    let bare = opencode_from_hit(opencode_hit(1_000, &bare), 2_000, None)
        .limited
        .unwrap();
    assert_eq!(bare.scope, Some(LimitScope::Unknown));
    assert_eq!(bare.model, None);
    // A reply that isn't a limit is no hit.
    let ok = serde_json::json!({"model": {"id": "gpt-6.2-astra"}, "finish": "stop"});
    assert_eq!(opencode_hit(1_000, &ok), None);
}

// Every other provider's limit keeps its wire shape: no scope fields.
#[test]
fn a_provider_wide_limit_serializes_without_scope_fields() {
    let l = Limited {
        resets_at_ms: 5,
        message: "weekly limit used up".into(),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&l).unwrap(),
        serde_json::json!({"resetsAtMs": 5, "message": "weekly limit used up"})
    );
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
    assert_eq!(result.windows[0].label, "5-hour");
    assert_eq!(result.windows[0].used_percent, 23.5);
    assert_eq!(result.windows[0].resets_at_ms, Some(1_738_425_600_000));
    assert_eq!(result.windows[1].label, "Weekly");
    assert_eq!(result.windows[1].resets_at_ms, Some(1_738_857_600_000));
}

#[test]
fn claude_statusline_accepts_a_decimal_epoch_reset() {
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
    assert_eq!(r.windows.len(), 1);
    assert_eq!(r.windows[0].label, "Monthly");
    assert_eq!(r.windows[0].group, None);
    assert_eq!(r.windows[0].used_percent, 23.0);
    assert_eq!(r.windows[0].resets_at_ms, Some(1_798_844_574_000));
    assert!(r.as_of_ms.is_some());
}

// The 2026-12-15 refusal: the reading before it stops at 99%, and the one
// written with it is the "premium" one, with no windows.
#[test]
fn a_codex_refusal_limits_the_window_that_was_nearly_used_up() {
    let refusal = concat!(
        r#"{"timestamp":"2026-12-15T18:13:10Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":99.0,"window_minutes":300,"resets_at":1797374940},"secondary":{"used_percent":58.0,"window_minutes":10080,"resets_at":1797726720}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-15T18:13:13.905Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"premium","primary":null,"secondary":null,"rate_limit_reached_type":null}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-15T18:13:13.911Z","type":"event_msg","payload":{"type":"task_complete","last_agent_message":null,"error":{"message":"You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at 2:49 PM.","codex_error_info":"usage_limit_exceeded"}}}"#,
    );
    let limited = |text: &str| codex_reading_from_text(text).unwrap().limited;
    let l = limited(refusal).unwrap();
    assert_eq!(l.resets_at_ms, 1_797_374_940_000);
    assert_eq!(l.message, "5-hour limit used up");
    // A later turn that ran, or a stale reading, says nothing is used up.
    let ran = r#"{"timestamp":"2026-12-15T19:00:00Z","type":"event_msg","payload":{"type":"task_complete","last_agent_message":"ok"}}"#;
    assert!(limited(&format!("{refusal}\n{ran}")).is_none());
    assert!(limited(&refusal.replace("1797374940", "1797350000")).is_none());
    assert!(limited(&refusal.replace("99.0", "2.0")).is_none());
}

// Records of 2026-12-29 (seconds past 12:00) for two-session cases.
fn rollout_reading(sec: u32, used: f64) -> String {
    format!(
        r#"{{"timestamp":"2026-12-29T12:00:{sec:02}Z","type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"limit_id":"codex","primary":{{"used_percent":{used:.1},"window_minutes":300,"resets_at":1798560000}}}}}}}}"#
    )
}

fn rollout_refused(sec: u32) -> String {
    format!(
        r#"{{"timestamp":"2026-12-29T12:00:{sec:02}Z","type":"event_msg","payload":{{"type":"task_complete","last_agent_message":null,"error":{{"message":"You've hit your usage limit.","codex_error_info":"usage_limit_exceeded"}}}}}}"#
    )
}

fn rollout_ran(sec: u32) -> String {
    format!(
        r#"{{"timestamp":"2026-12-29T12:00:{sec:02}Z","type":"event_msg","payload":{{"type":"task_complete","last_agent_message":"ok"}}}}"#
    )
}

/// The reading across rollout files, each given with the second it was last
/// written, and how many of them were opened.
fn read_rollouts(name: &str, files: &[(u32, &[String])]) -> (ProviderLimits, usize) {
    let dir = std::env::temp_dir().join(format!("bram-limits-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = ms("2026-12-29T12:00:00Z") as u64;
    let mut stamped = Vec::new();
    for (i, (written, lines)) in files.iter().enumerate() {
        let path = dir.join(format!("rollout-{i}.jsonl"));
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let at = std::time::UNIX_EPOCH
            + std::time::Duration::from_millis(base + u64::from(*written) * 1000);
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(at).unwrap();
        stamped.push((Some(at), f.metadata().unwrap().len(), path));
    }
    stamped.sort_by(|a, b| b.0.cmp(&a.0));
    let mut cache = Vec::new();
    let reading = codex_reading_in_rollouts(stamped.clone(), &mut cache).unwrap();
    assert_eq!(
        codex_reading_in_rollouts(stamped, &mut cache).as_ref(),
        Some(&reading),
        "the cached read differs"
    );
    let _ = std::fs::remove_dir_all(&dir);
    (reading, cache.len())
}

#[test]
fn a_codex_refusal_in_a_newer_session_counts() {
    let older = [rollout_reading(1, 99.0), rollout_ran(2)];
    let newer = [rollout_refused(10)];
    let (r, opened) = read_rollouts("newer", &[(2, &older), (10, &newer)]);
    assert_eq!(r.windows[0].used_percent, 99.0);
    let l = r.limited.unwrap();
    assert_eq!(l.resets_at_ms, 1_798_560_000_000);
    assert_eq!(l.message, "5-hour limit used up");
    assert_eq!(opened, 2);
}

#[test]
fn a_codex_success_after_a_refusal_clears_it_in_either_session() {
    // In the refused session.
    let older = [rollout_reading(1, 99.0)];
    let newer = [rollout_refused(10), rollout_ran(20)];
    let (r, _) = read_rollouts("clear-newer", &[(1, &older), (20, &newer)]);
    assert!(r.limited.is_none());
    // In the session holding the reading.
    let older = [rollout_reading(1, 99.0), rollout_ran(20)];
    let newer = [rollout_refused(10)];
    let (r, _) = read_rollouts("clear-older", &[(20, &older), (10, &newer)]);
    assert!(r.limited.is_none());
}

#[test]
fn a_codex_refusal_in_a_newer_session_needs_a_live_nearly_used_up_window() {
    let newer = [rollout_refused(10)];
    // Reset since the reading, before the refusal.
    let reset = [rollout_reading(1, 99.0).replace("1798560000", "1798545605")];
    let (r, _) = read_rollouts("reset", &[(1, &reset), (10, &newer)]);
    assert!(r.limited.is_none());
    let low = [rollout_reading(1, 89.0)];
    let (r, _) = read_rollouts("low", &[(1, &low), (10, &newer)]);
    assert!(r.limited.is_none());
}

#[test]
fn overlapping_codex_sessions_are_ordered_by_their_events_times() {
    // The file written last holds the older reading and the older success.
    let long = [rollout_reading(1, 40.0), rollout_ran(5), {
        r#"{"timestamp":"2026-12-29T12:00:30Z","type":"response_item","payload":{"type":"message"}}"#
            .to_string()
    }];
    let short = [rollout_reading(8, 99.0), rollout_refused(10)];
    let (r, opened) = read_rollouts("overlap", &[(30, &long), (10, &short)]);
    assert_eq!(r.windows[0].used_percent, 99.0);
    assert!(r.limited.is_some());
    assert_eq!(opened, 2);
}

#[test]
fn a_codex_session_last_written_before_the_reading_is_not_opened() {
    let older = [rollout_reading(1, 99.0), rollout_refused(2)];
    let newer = [rollout_reading(10, 20.0)];
    let (r, opened) = read_rollouts("bound", &[(2, &older), (10, &newer)]);
    assert_eq!(r.windows[0].used_percent, 20.0);
    assert!(r.limited.is_none());
    assert_eq!(opened, 1);
}

#[test]
fn a_single_models_limit_is_not_read_as_codexs() {
    let line = |id: &str, used: f64| {
        format!(
            r#"{{"timestamp":"2026-07-23T21:55:36.273Z","type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"limit_id":"{id}","primary":{{"used_percent":{used},"window_minutes":10080,"resets_at":1785448528}}}}}}}}"#
        )
    };
    let text = [line("codex", 41.0), line("codex_bengalfox", 0.0)].join("\n");
    let r = codex_reading_from_text(&text).unwrap();
    assert_eq!(r.windows[0].used_percent, 41.0);
    assert!(codex_reading_from_text(&line("codex_bengalfox", 0.0)).is_none());
}

#[test]
fn a_failed_agy_run_leaves_a_good_reading_alone() {
    let now = 1_796_850_000_000;
    let failed = ProviderLimits {
        provider: "antigravity".into(),
        unavailable: Some("agy /usage timed out after 30 seconds".into()),
        ..Default::default()
    };
    let good = ProviderLimits {
        provider: "antigravity".into(),
        windows: vec![window("Weekly".into(), None, Some(10080), 27.0, None)],
        ..Default::default()
    };
    assert_eq!(
        agy_reading_to_keep(&failed, Some(good.clone()), now),
        Some(good.clone())
    );
    assert_eq!(agy_reading_to_keep(&good, Some(good.clone()), now), None);
    assert_eq!(agy_reading_to_keep(&failed, None, now), None);
}

// A live payload, captured 2026-12-09 from Claude Code 2.1.340 by a
// throwaway session whose statusLine wrote its input to a file (paths and
// ids replaced). The documented-shape test above is from the docs; this one
// is what Claude actually sends.
const CLAUDE_LIVE_PAYLOAD: &str = r#"{"session_id":"s-live","transcript_path":"/tmp/t.jsonl","cwd":"/tmp/project","scratchpad_dir":"/tmp/scratch","prompt_id":"p1","effort":{"level":"medium"},"session_name":"Single word reply","model":{"id":"claude-opus-5-5","display_name":"Opus 5.5"},"workspace":{"current_dir":"/tmp/project","project_dir":"/tmp/project","added_dirs":[]},"version":"2.1.340","output_style":{"name":"default"},"cost":{"total_cost_usd":0.1858152,"total_duration_ms":9976,"total_api_duration_ms":1092,"total_lines_added":0,"total_lines_removed":0},"context_window":{"total_input_tokens":39521,"total_output_tokens":4,"context_window_size":1000000,"current_usage":{"input_tokens":2,"output_tokens":4,"cache_creation_input_tokens":22782,"cache_read_input_tokens":16737},"used_percentage":10,"remaining_percentage":90},"exceeds_200k_tokens":false,"prompt_cache":{"warm":true,"caching_observed":true,"ttl":"1h","expires_at":1796847409,"requests":1,"misses":0,"expected_rebuilds":0,"hit_ratio":0.42349636901900256,"cache_write_tokens":22782,"miss_recache_tokens":0,"last_miss_at":null,"last_miss_cause":null,"miss_causes":{},"recache_tokens_if_cold":39521},"fast_mode":false,"thinking":{"enabled":true},"rate_limits":{"five_hour":{"used_percentage":4,"resets_at":1796859600},"seven_day":{"used_percentage":9,"resets_at":1797246000}}}"#;

#[test]
fn claude_live_payload_gives_both_windows() {
    let data: ClaudeStatus = serde_json::from_str(CLAUDE_LIVE_PAYLOAD).unwrap();
    let r = claude_reading(&data);
    let got: Vec<_> = r
        .windows
        .iter()
        .map(|w| (w.label.as_str(), w.used_percent, w.resets_at_ms))
        .collect();
    assert_eq!(
        got,
        [
            ("5-hour", 4.0, Some(1_796_859_600_000)),
            ("Weekly", 9.0, Some(1_797_246_000_000)),
        ]
    );
    assert_eq!(r.model.as_deref(), Some("Opus 5.5"));
}

// Finding 5: a payload without the 5-hour window keeps the stored one (with
// its own reading time) instead of erasing it; an expired one is dropped.
#[test]
fn a_claude_payload_missing_a_window_keeps_the_stored_one() {
    let now = 1_796_850_000_000;
    let stored_window = |minutes, used, reset| LimitWindow {
        label: window_name(minutes),
        window_minutes: Some(minutes),
        used_percent: used,
        resets_at_ms: Some(reset),
        ..Default::default()
    };
    let stored = ProviderLimits {
        provider: "claude".into(),
        windows: vec![
            stored_window(300, 40.0, now + 3_600_000),
            stored_window(10080, 10.0, now + 86_400_000),
        ],
        ..Default::default()
    };
    let data: ClaudeStatus = serde_json::from_str(
        r#"{"session_id":"s","rate_limits":{"seven_day":{"used_percentage":12,"resets_at":1797246000}}}"#,
    )
    .unwrap();
    let merged = merge_claude(Some(&stored), claude_reading(&data), now);
    let got: Vec<_> = merged
        .windows
        .iter()
        .map(|w| (w.label.as_str(), w.used_percent))
        .collect();
    assert_eq!(got, [("5-hour", 40.0), ("Weekly", 12.0)]);

    let expired = ProviderLimits {
        windows: vec![stored_window(300, 40.0, now - 1)],
        ..stored
    };
    let merged = merge_claude(Some(&expired), claude_reading(&data), now);
    assert_eq!(merged.windows.len(), 1);
}

// Finding 6: a zero reset is "none", and an Antigravity pool the account
// doesn't have (0% used, epoch reset) isn't listed.
#[test]
fn a_zero_reset_means_none_and_an_absent_antigravity_pool_is_left_out() {
    assert_eq!(
        window("x".into(), None, None, 5.0, Some(0)).resets_at_ms,
        None
    );
    let fixture = serde_json::json!({"command":{"data":{"groups":[
        {"name":"Gemini Models","buckets":[{"window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-09T22:53:43Z"}]},
        {"name":"Claude and GPT models","buckets":[{"window":"weekly","remaining_fraction":1.0,"reset_time":"1970-01-01T00:00:00Z"}]}
    ]}}});
    let windows = antigravity_windows(&fixture);
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].group.as_deref(), Some("Gemini Models"));
}

// Finding 8: an empty `rate_limits` doesn't hide an older real reading.
#[test]
fn an_empty_codex_rate_limits_line_does_not_end_the_search() {
    let text = concat!(
        r#"{"timestamp":"2026-12-02T20:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":10.0,"window_minutes":300,"resets_at":1798844574}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-02T21:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":null,"secondary":null}}}"#,
    );
    let r = codex_reading_from_text(text).unwrap();
    assert_eq!(r.windows.len(), 1);
    assert_eq!(r.windows[0].label, "5-hour");
}

// Finding 3: output larger than a pipe buffer must not block the child
// until the timeout.
#[cfg(unix)]
#[test]
fn a_large_output_is_read_while_the_command_runs() {
    let mut command = std::process::Command::new("/bin/sh");
    command.args(["-c", "head -c 1000000 /dev/zero"]);
    let started = std::time::Instant::now();
    let (status, bytes) = run_with_timeout(command, std::time::Duration::from_secs(10)).unwrap();
    assert!(status.success());
    assert_eq!(bytes.len(), 1_000_000);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

// limits-review-fixes-on-524: the live payload implies the session's
// compaction point (39,521 tokens at 10% of the auto-compact window: about
// 395k, Claude Code's default for 1M models since 2.1.334), kept per session.
// A coarse early reading stores nothing, a sharper later one replaces, and a
// post after a compaction (a lower percentage) doesn't undo it.
#[test]
fn claude_compaction_point_is_derived_and_recorded_per_session() {
    let data: ClaudeStatus = serde_json::from_str(CLAUDE_LIVE_PAYLOAD).unwrap();
    assert_eq!(claude_compaction_point_of(&data), Some((395_210, 10)));
    assert_eq!(claude_window_size(&data), Some(1_000_000));
    let at = |tokens: u64, pct: u64| -> ClaudeStatus {
        serde_json::from_value(serde_json::json!({
            "session_id": "s",
            "context_window": {"context_window_size": 1_000_000, "total_input_tokens": tokens, "used_percentage": pct}
        }))
        .unwrap()
    };
    // Under 5% the whole-number percentage is too coarse; no tokens, nothing.
    assert_eq!(claude_compaction_point_of(&at(20_000, 2)), None);
    assert_eq!(claude_compaction_point_of(&at(0, 10)), None);
    // An auto-compact window set to the full 1M (this Mac, 2026-12-09):
    // the point is the window.
    assert_eq!(
        claude_compaction_point_of(&at(123_310, 12)),
        Some((1_027_583, 12))
    );
    assert!(note_claude_status("s-point-a", &at(39_521, 10)));
    assert!(!note_claude_status("s-point-a", &at(39_521, 10)));
    assert!(note_claude_status("s-point-a", &at(79_600, 20)));
    // Coarser (a post after a compaction) leaves the sharper one in place.
    assert!(!note_claude_status("s-point-a", &at(19_000, 5)));
    assert_eq!(claude_compaction_point("s-point-a"), Some(398_000));
    assert_eq!(claude_compaction_point("s-point-none"), None);
    let no_window: ClaudeStatus = serde_json::from_str(r#"{"session_id":"s"}"#).unwrap();
    assert_eq!(claude_compaction_point_of(&no_window), None);
    assert_eq!(claude_window_size(&no_window), None);
}

/// Post a status with an unchanged 1M model window; whether the point changed.
fn note_tokens_at(session: &str, tokens: u64, pct: u64) -> bool {
    let data: ClaudeStatus = serde_json::from_value(serde_json::json!({
        "session_id": session,
        "context_window": {"context_window_size": 1_000_000, "total_input_tokens": tokens, "used_percentage": pct}
    }))
    .unwrap();
    note_claude_status(session, &data)
}

#[test]
fn claude_compaction_point_follows_autocompact_changes_in_both_directions() {
    let session = "s-autocompact-change";
    assert!(note_tokens_at(session, 273_978, 68));
    assert!(note_tokens_at(session, 273_978, 27));
    assert_eq!(claude_compaction_point(session), Some(1_014_733));
    assert!(note_tokens_at(session, 273_978, 68));
    assert_eq!(claude_compaction_point(session), Some(402_909));
    // A smaller window can also arrive at a lower percentage after compaction.
    assert!(note_tokens_at(session, 20_000, 10));
    assert_eq!(claude_compaction_point(session), Some(200_000));
}

#[test]
fn claude_compaction_point_allows_for_rounding_in_both_readings() {
    // At a 400k limit, 49.6% rounds to 50% and 25.4% rounds to 25%.
    // Neither reading alone accounts for the whole difference.
    let session = "s-autocompact-rounding";
    assert!(note_tokens_at(session, 198_400, 50));
    assert!(!note_tokens_at(session, 101_600, 25));
    assert_eq!(claude_compaction_point(session), Some(396_800));
}

fn switch_history(
    partners: &[&str],
    paired: &[(&str, usize)],
    recent: &[(&str, u64)],
) -> SwitchHistory {
    SwitchHistory {
        partners: partners.iter().map(|p| p.to_string()).collect(),
        paired: paired.iter().map(|(p, n)| (p.to_string(), *n)).collect(),
        recent: recent.iter().map(|(p, t)| (p.to_string(), *t)).collect(),
    }
}

fn order_of(ranked: &[SwitchCandidate]) -> Vec<(&str, SwitchReason)> {
    ranked
        .iter()
        .map(|c| (c.provider.as_str(), c.reason))
        .collect()
}

#[test]
fn switch_targets_rank_partner_then_pairings_then_recency_then_fixed_order() {
    // Antigravity is the newest session here and pairs most often, but Codex
    // is this session's partner, so Codex leads (Jon, 2026-12-09: the demo
    // offered Antigravity at 0% while Codex is the agent this project
    // switches to).
    let h = switch_history(
        &["codex"],
        &[("antigravity", 5), ("codex", 3)],
        &[("antigravity", 300), ("opencode", 200), ("codex", 100)],
    );
    assert_eq!(
        order_of(&rank_switch_targets("claude", &h)),
        vec![
            ("codex", SwitchReason::Partner),
            ("antigravity", SwitchReason::PairedHere),
            ("opencode", SwitchReason::RecentHere),
        ]
    );
}

#[test]
fn switch_targets_without_history_follow_the_fixed_order_and_skip_the_current() {
    let ranked = rank_switch_targets("codex", &SwitchHistory::default());
    assert_eq!(
        order_of(&ranked),
        vec![
            ("antigravity", SwitchReason::Default),
            ("opencode", SwitchReason::Default),
            ("claude", SwitchReason::Default),
        ]
    );
    // Every provider once, the current one absent, whatever history says.
    let h = switch_history(
        &["codex", "claude"],
        &[("claude", 9), ("codex", 1)],
        &[("claude", 5)],
    );
    let ranked = rank_switch_targets("claude", &h);
    assert_eq!(ranked.len(), 3);
    assert!(ranked.iter().all(|c| c.provider != "claude"));
    assert_eq!(order_of(&ranked)[0], ("codex", SwitchReason::Partner));
}

#[test]
fn switch_targets_break_ties_by_the_fixed_order() {
    let h = switch_history(&[], &[("opencode", 2), ("codex", 2)], &[("antigravity", 7)]);
    assert_eq!(
        order_of(&rank_switch_targets("claude", &h)),
        vec![
            ("codex", SwitchReason::PairedHere),
            ("opencode", SwitchReason::PairedHere),
            ("antigravity", SwitchReason::RecentHere),
        ]
    );
    assert_eq!(
        switch_order_trace(&rank_switch_targets("claude", &h)),
        "codex:pairedHere,opencode:pairedHere,antigravity:recentHere"
    );
    assert_eq!(switch_order_trace(&[]), "-");
}

// ---- limits-model-cap-offers-another-model ---------------------------------------

/// The refusal from session a65074e6 (2026-12-11), trimmed to the fields read.
const FABLE_REFUSAL: &str = r#"{"type":"assistant","timestamp":"2026-12-11T09:18:08.233Z","message":{"model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence","content":[{"type":"text","text":"You've hit your Fable limit · resets Dec 13 at 5am (America/Los_Angeles)"}]},"apiError":"usage_limit_reached","apiErrorParams":{"rate_limit_info":{"status":"rejected","resetsAt":1797166800,"rateLimitType":"seven_day_overage_included"},"plan_limit_line":"You've hit your Fable limit · resets Dec 13 at 5am (America/Los_Angeles)"},"quotaLimits":{"status":"rejected","resetsAt":1797166800},"error":"rate_limit","isApiErrorMessage":true}"#;

fn ms(iso: &str) -> i64 {
    crate::parse_iso_to_epoch_ms(iso).unwrap()
}

#[test]
fn a_fable_refusal_is_a_cap_with_its_structured_reset() {
    let entry: serde_json::Value = serde_json::from_str(FABLE_REFUSAL).unwrap();
    let cap = claude_model_cap(&entry, 0).unwrap();
    assert_eq!(cap.provider, "claude");
    assert_eq!(cap.model, "Fable");
    assert_eq!(cap.resets_at_ms, Some(ms("2026-12-13T13:00:00Z")));
    assert_eq!(cap.seen_at_ms, ms("2026-12-11T09:18:08.233Z"));
}

#[test]
fn the_reset_text_alone_reads_to_the_same_moment() {
    let seen = ms("2026-12-11T09:18:08Z");
    assert_eq!(
        parse_reset_text(
            "You've hit your Fable limit · resets Dec 13 at 5am (America/Los_Angeles)",
            seen
        ),
        Some(ms("2026-12-13T13:00:00Z"))
    );
    // Without the structured field, the record falls back to its text.
    let mut entry: serde_json::Value = serde_json::from_str(FABLE_REFUSAL).unwrap();
    entry.as_object_mut().unwrap().remove("apiErrorParams");
    entry.as_object_mut().unwrap().remove("quotaLimits");
    let cap = claude_model_cap(&entry, 0).unwrap();
    assert_eq!(cap.resets_at_ms, Some(ms("2026-12-13T13:00:00Z")));
}

#[test]
fn an_opus_cap_reads_and_offers_sonnet() {
    let text = "You've hit your Opus limit · resets 5:30pm (America/New_York)";
    assert_eq!(capped_model_from_text(text).as_deref(), Some("Opus"));
    // Seen at 04:18 EST: the reset is later the same day.
    assert_eq!(
        parse_reset_text(text, ms("2026-12-11T09:18:00Z")),
        Some(ms("2026-12-11T22:30:00Z"))
    );
    assert_eq!(
        model_switch_target("claude", "Opus").as_deref(),
        Some("sonnet")
    );
    assert_eq!(
        model_switch_target("claude", "Fable").as_deref(),
        Some("opus")
    );
}

#[test]
fn a_reset_without_a_date_is_the_next_such_time() {
    // 09:18 GMT is past 3am, so tomorrow's.
    assert_eq!(
        parse_reset_text("resets 3am (Europe/London)", ms("2026-12-11T09:18:00Z")),
        Some(ms("2026-12-12T03:00:00Z"))
    );
}

#[test]
fn a_date_without_a_year_is_the_next_such_date() {
    // A weekly reset across the new year.
    assert_eq!(
        parse_reset_text("resets Jan 2 at 5am (UTC)", ms("2026-12-30T10:00:00Z")),
        Some(ms("2027-01-02T05:00:00Z"))
    );
    // Daylight time in force in July.
    assert_eq!(
        parse_reset_text(
            "resets Jul 4 at 5am (America/Los_Angeles)",
            ms("2026-06-01T00:00:00Z")
        ),
        Some(ms("2026-07-04T12:00:00Z"))
    );
}

#[test]
fn an_unparseable_reset_leaves_the_cap_without_one() {
    let seen = ms("2026-12-11T09:18:00Z");
    for text in [
        "You've hit your Fable limit · resets soon",
        "You've hit your Fable limit · resets Dec 13 at 5am",
        "You've hit your Fable limit · resets Dec 13 at 5am (Mars/Olympus)",
        "You've hit your Fable limit · resets Dec 13 at 25pm (UTC)",
    ] {
        assert_eq!(parse_reset_text(text, seen), None, "{text}");
        let entry = serde_json::json!({
            "type": "assistant",
            "isApiErrorMessage": true,
            "apiError": "usage_limit_reached",
            "message": {"content": [{"type": "text", "text": text}]}
        });
        let cap = claude_model_cap(&entry, seen).unwrap();
        assert_eq!(cap.resets_at_ms, None);
        assert_eq!(cap.seen_at_ms, seen);
        assert!(cap_live(&cap, seen + 60_000));
        assert!(!cap_live(&cap, seen + UNREAD_CAP_TTL_MS));
    }
}

#[test]
fn a_window_limit_names_no_model() {
    for text in [
        "You've hit your limit · resets 3pm (UTC)",
        "You've hit your weekly limit · resets Dec 13 at 5am (UTC)",
        "You've hit your usage limit",
        "API Error: Can't reach the API server",
    ] {
        assert_eq!(capped_model_from_text(text), None, "{text}");
    }
}

#[test]
fn only_claude_gets_a_model_offer_so_the_agent_switch_comes_second_elsewhere() {
    let now = ms("2026-12-11T10:00:00Z");
    let cap = |provider: &str, model: &str| ModelCap {
        provider: provider.into(),
        model: model.into(),
        resets_at_ms: Some(now + 3_600_000),
        seen_at_ms: now,
        switch_to: None,
    };
    let caps = vec![cap("claude", "Fable"), cap("codex", "GPT-5.3-Codex-Spark")];
    let claude = attach_caps(
        ProviderLimits {
            provider: "claude".into(),
            ..Default::default()
        },
        &caps,
        now,
    );
    assert_eq!(claude.model_caps.len(), 1);
    assert_eq!(claude.model_caps[0].switch_to.as_deref(), Some("opus"));
    let codex = attach_caps(
        ProviderLimits {
            provider: "codex".into(),
            ..Default::default()
        },
        &caps,
        now,
    );
    assert_eq!(codex.model_caps[0].switch_to, None);
    for p in ["codex", "opencode", "antigravity"] {
        assert_eq!(model_switch_target(p, "anything"), None);
    }
    // Lapsed caps aren't attached.
    let later = attach_caps(claude.clone(), &caps, now + 3_600_000);
    assert!(later.model_caps.is_empty());
    let value = serde_json::to_value(&claude).unwrap();
    assert_eq!(value["modelCaps"][0]["switchTo"], "opus");
    assert_eq!(value["modelCaps"][0]["resetsAtMs"], now + 3_600_000);
}

#[test]
fn caps_are_stored_once_per_model_and_lapse() {
    let dir = std::env::temp_dir().join(format!(
        "bram-model-caps-{}-{}",
        std::process::id(),
        now_ms()
    ));
    let now = ms("2026-12-11T10:00:00Z");
    let fable = ModelCap {
        provider: "claude".into(),
        model: "Fable".into(),
        resets_at_ms: Some(now + 1_000),
        seen_at_ms: now,
        switch_to: None,
    };
    assert_eq!(store_cap_in(&dir, fable.clone(), now), Ok(true));
    // The second refusal for the same cap doesn't rewrite.
    let repeat = ModelCap {
        seen_at_ms: now + 500,
        ..fable.clone()
    };
    assert_eq!(store_cap_in(&dir, repeat, now + 500), Ok(false));
    // A later cap for the same model replaces it; the lapsed one goes.
    let next = ModelCap {
        resets_at_ms: Some(now + 9_000),
        seen_at_ms: now + 2_000,
        ..fable
    };
    assert_eq!(store_cap_in(&dir, next.clone(), now + 2_000), Ok(true));
    assert_eq!(read_caps_in(&dir), vec![next]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_codex_model_reading_used_up_is_a_cap() {
    let now = ms("2026-07-23T22:00:00Z");
    let line = |used: f64, reached: &str| {
        format!(
            r#"{{"timestamp":"2026-07-23T21:55:36.273Z","type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"limit_id":"codex_bengalfox","limit_name":"GPT-5.3-Codex-Spark","primary":{{"used_percent":{used},"window_minutes":10080,"resets_at":1785448528}},"secondary":null,"rate_limit_reached_type":{reached}}}}}}}"#
        )
    };
    let account = r#"{"timestamp":"2026-07-23T21:56:00.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","limit_name":null,"primary":{"used_percent":100.0,"window_minutes":300,"resets_at":1785448528}}}}"#;
    assert!(codex_model_caps_from_text(&line(0.0, "null"), now).is_empty());
    let caps = codex_model_caps_from_text(&format!("{}\n{}", line(100.0, "null"), account), now);
    assert_eq!(caps.len(), 1);
    assert_eq!(caps[0].model, "GPT-5.3-Codex-Spark");
    assert_eq!(caps[0].resets_at_ms, Some(1_785_448_528_000));
    // The newest reading per limit decides: room again means no cap.
    let recovered = format!("{}\n{}", line(100.0, "null"), line(10.0, "null"));
    assert!(codex_model_caps_from_text(&recovered, now).is_empty());
    assert_eq!(
        codex_model_caps_from_text(&line(40.0, "\"primary\""), now).len(),
        1
    );
}

#[test]
fn only_a_pane_sent_model_switch_skips_the_menu_reject() {
    assert_eq!(model_switch_command("/model opus"), Some("opus"));
    assert_eq!(model_switch_command(" /model sonnet \n"), Some("sonnet"));
    assert_eq!(model_switch_command("/model"), None);
    assert_eq!(model_switch_command("/models opus"), None);
    assert_eq!(model_switch_command("please /model opus"), None);
    let sent = 1_000_000;
    assert!(model_switch_skips_invalidation(
        "pty-menu-user-reject",
        sent,
        sent + 5_000
    ));
    // No switch sent, a stale one, or a reason other than a menu close.
    assert!(!model_switch_skips_invalidation(
        "pty-menu-user-reject",
        0,
        sent
    ));
    assert!(!model_switch_skips_invalidation(
        "pty-menu-user-reject",
        sent,
        sent + MODEL_SWITCH_EXPECT_MS + 1
    ));
    assert!(!model_switch_skips_invalidation(
        "esc-interrupt",
        sent,
        sent + 5_000
    ));
}

#[test]
fn the_switch_expectation_is_taken_once() {
    let now = 2_000_000;
    note_model_switch_sent(now);
    assert!(take_model_switch_expectation(
        "pty-menu-user-reject",
        now + 10
    ));
    assert!(!take_model_switch_expectation(
        "pty-menu-user-reject",
        now + 20
    ));
}

#[test]
fn a_changed_window_drops_the_old_compaction_point() {
    let post = |size: u64, tokens: u64, pct: u8| {
        let data: ClaudeStatus = serde_json::from_value(serde_json::json!({
            "session_id": "s-window",
            "context_window": {"context_window_size": size, "total_input_tokens": tokens, "used_percentage": pct}
        }))
        .unwrap();
        note_claude_status("s-window", &data)
    };
    let point = || claude_compaction_point("s-window");
    assert!(post(200_000, 160_000, 80));
    assert_eq!(point(), Some(200_000));
    // A post that names no window says nothing about a change.
    assert!(!post(0, 20_000, 10));
    assert_eq!(point(), Some(200_000));
    // `/model` to a 1M model: the same tokens are a lower percentage.
    assert!(post(1_000_000, 160_000, 16));
    assert_eq!(point(), Some(1_000_000));
    // Too early in the new window to derive a point: no point, not the old one.
    assert!(post(200_000, 8_000, 4));
    assert_eq!(point(), None);
}
