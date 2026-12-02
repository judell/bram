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
