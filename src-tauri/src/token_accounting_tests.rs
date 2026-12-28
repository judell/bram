use super::*;
use crate::format_iso_utc_ms;

fn assistant(id: &str, ts: &str, input: u64, read: u64, create: u64, out: u64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","isSidechain":false,"message":{{"id":"{id}","model":"claude-opus-5-5","role":"assistant","content":[{{"type":"text","text":"x"}}],"usage":{{"input_tokens":{input},"cache_read_input_tokens":{read},"cache_creation_input_tokens":{create},"output_tokens":{out},"server_tool_use":{{"web_search_requests":0}}}}}}}}"#
    )
}

fn t(iso: &str) -> i64 {
    crate::parse_iso_to_epoch_ms(iso).unwrap()
}

#[test]
fn claude_streamed_record_counts_once_with_the_last_usage() {
    let text = [
        assistant("msg_1", "2026-11-01T10:00:00.000Z", 2, 100, 50, 10),
        // the same message streamed again, one record per content block
        assistant("msg_1", "2026-11-01T10:00:01.000Z", 2, 100, 50, 430),
        assistant("msg_2", "2026-11-01T10:00:09.000Z", 3, 200, 0, 7),
        r#"{"type":"assistant","timestamp":"2026-11-01T10:00:10.000Z","message":{"id":"msg_3","model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0},"content":[]}}"#
            .to_string(),
    ]
    .join("\n");
    let pf = parse_claude_text(&text, "s1", Thread::Main, None);
    assert_eq!(
        pf.calls.len(),
        2,
        "synthetic skipped, streamed counted once"
    );
    let c = &pf.calls[0];
    assert_eq!(c.output, 430, "the last record's usage");
    assert_eq!(
        c.at_ms,
        t("2026-11-01T10:00:00.000Z"),
        "the first record's time"
    );
    assert_eq!(c.context, 2 + 100 + 50);
    assert_eq!(c.input, 2);
    assert_eq!(pf.calls[1].context, 203);
    assert_eq!(pf.unreadable, 0);
}

#[test]
fn claude_subagent_file_keeps_its_agent_and_is_not_main() {
    let text = assistant("msg_a", "2026-11-01T10:00:00.000Z", 1, 10, 0, 5);
    let pf = parse_claude_text(&text, "s1", Thread::Subagent, Some("a1d139ff".into()));
    assert_eq!(pf.thread, Some(Thread::Subagent));
    assert_eq!(pf.agent_id.as_deref(), Some("a1d139ff"));
    assert_eq!(pf.session_id, "s1");
    assert_eq!(pf.calls.len(), 1);
}

#[test]
fn an_unparseable_line_is_counted_not_dropped_silently() {
    let text = format!(
        "{}\nthis is not json\n{{\"type\":\"assistant\"\n",
        assistant("msg_1", "2026-11-01T10:00:00.000Z", 1, 1, 1, 1)
    );
    let pf = parse_claude_text(&text, "s1", Thread::Main, None);
    assert_eq!(pf.calls.len(), 1);
    assert_eq!(pf.unreadable, 2);
}

fn codex_count(ts: &str, ordinal: u64, total: u64, input: u64, cached: u64, out: u64) -> String {
    format!(
        r#"{{"timestamp":"{ts}","ordinal":{ordinal},"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"total_tokens":{total}}},"last_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"cache_write_input_tokens":0,"output_tokens":{out},"reasoning_output_tokens":3,"total_tokens":{total}}}}},"rate_limits":{{"primary":{{"used_percent":7.0,"window_minutes":300,"resets_at":1}},"secondary":{{"used_percent":43.0,"window_minutes":10080,"resets_at":2}}}}}}}}"#
    )
}

const CODEX_META: &str = r#"{"timestamp":"2026-11-09T15:00:00.000Z","ordinal":0,"type":"session_meta","payload":{"id":"main-1","cwd":"/r"}}"#;
const CODEX_TURN: &str = r#"{"timestamp":"2026-11-09T15:00:01.000Z","ordinal":1,"type":"turn_context","payload":{"model":"gpt-6-astra","cwd":"/r"}}"#;

#[test]
fn codex_pair_with_a_repeat_counts_two_calls_and_reads_context_as_input() {
    let text = [
        CODEX_META.to_string(),
        CODEX_TURN.to_string(),
        codex_count("2026-11-09T15:00:05.000Z", 2, 1000, 900, 800, 100),
        // the same event again: an unchanged running total is a repeat
        codex_count("2026-11-09T15:00:05.500Z", 3, 1000, 900, 800, 100),
        codex_count("2026-11-09T15:00:09.000Z", 4, 2400, 1300, 1200, 100),
        r#"{"timestamp":"2026-11-09T15:00:10.000Z","ordinal":5,"type":"event_msg","payload":{"type":"token_count","info":null}}"#
            .to_string(),
    ]
    .join("\n");
    let pf = parse_codex_text(&text, "fallback");
    assert_eq!(pf.calls.len(), 2);
    let c = &pf.calls[0];
    assert_eq!(c.model, "gpt-6-astra");
    assert_eq!(
        c.context, 900,
        "input_tokens already includes the cached part"
    );
    assert_eq!(c.cache_read, 800);
    assert_eq!(c.input, 100, "the remainder after cache");
    assert_eq!(c.reasoning, Some(3));
    assert_eq!(pf.thread, Some(Thread::Main));
    assert_eq!(pf.session_id, "main-1");
    let q = pf.quota.unwrap();
    assert_eq!(q.primary.unwrap().used_percent, Some(7.0));
    assert_eq!(q.secondary.unwrap().window_minutes, Some(10080));
}

#[test]
fn codex_subagent_fork_skips_the_copied_history_and_reports_its_parent() {
    let shell_records = |ordinal: u64, name: &str| {
        format!(
            r#"{{"timestamp":"2026-11-09T14:00:01.000Z","ordinal":{ordinal},"type":"response_item","payload":{{"type":"function_call","name":"exec_command","call_id":"{name}","arguments":"{{\"cmd\":\"cat src/{name}.rs\"}}"}}}}
{{"timestamp":"2026-11-09T14:00:01.000Z","ordinal":{},"type":"response_item","payload":{{"type":"function_call_output","call_id":"{name}","output":"text"}}}}"#,
            ordinal + 1
        )
    };
    let meta = r#"{"timestamp":"2026-11-09T15:00:00.000Z","ordinal":0,"type":"session_meta","payload":{"id":"child-1","parent_thread_id":"parent-1","thread_source":"subagent","agent_nickname":"Parfit","subagent_history_start_ordinal":10,"cwd":"/r"}}"#;
    let text = [
        meta.to_string(),
        // copied from the parent: before the start ordinal
        codex_count("2026-11-09T14:00:00.000Z", 5, 9000, 8000, 7000, 50),
        shell_records(6, "copied"),
        r#"{"timestamp":"2026-11-09T14:00:02.000Z","ordinal":8,"type":"compacted","payload":{}}"#
            .to_string(),
        shell_records(10, "own"),
        codex_count("2026-11-09T15:00:05.000Z", 12, 500, 400, 0, 20),
    ]
    .join("\n");
    let pf = parse_codex_text(&text, "x");
    let read: Vec<&str> = pf.reads.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(read, ["src/own.rs"], "only the child's own read");
    assert_eq!(pf.compactions, 0);
    assert_eq!(pf.calls.len(), 1, "only the child's own call");
    assert_eq!(pf.calls[0].context, 400);
    assert_eq!(pf.thread, Some(Thread::Subagent));
    assert_eq!(pf.session_id, "parent-1");
    assert_eq!(pf.agent_id.as_deref(), Some("child-1"));
    assert_eq!(pf.label.as_deref(), Some("Parfit"));
}

#[test]
fn opencode_input_excludes_cache_so_context_adds_it_back() {
    let row = r#"{"time":{"created":1794441583052,"completed":1794441586756},"agent":"build","model":{"id":"claude-fable-5-2","providerID":"anthropic"},"tokens":{"input":4,"output":117,"reasoning":30,"cache":{"read":30633,"write":12}},"content":[]}"#;
    let c = opencode_call(row, 0).unwrap().unwrap();
    assert_eq!(c.context, 4 + 30633 + 12);
    assert_eq!(c.cache_read, 30633);
    assert_eq!(c.cache_creation, 12);
    assert_eq!(c.output, 117);
    assert_eq!(c.reasoning, Some(30));
    assert_eq!(c.model, "claude-fable-5-2");
    assert_eq!(c.at_ms, 1794441583052);
    assert_eq!(opencode_call(r#"{"content":[]}"#, 0).unwrap(), None);
    assert!(opencode_call("nope", 0).is_err());
}

const SRC: &str = r##"fn a() {
    let s = "}{ not code";
    let c = '{';
    let lt: &'static str = "x";
}
#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &str = r#"}}}"#;
    #[test]
    fn t() {
        assert_eq!(format!("{}", 1), "1");
    }
}
fn after() {}
#[cfg(test)]
#[path = "x.rs"]
mod other;
#[cfg(test)]
mod second {
    // } in a comment
    fn q() {}
}
"##;

#[test]
fn test_spans_skip_braces_in_strings_chars_and_comments() {
    let spans = test_spans(SRC);
    assert_eq!(spans, vec![(6, 14), (19, 23)], "{spans:?}");
}

#[test]
fn read_result_lines_inside_and_outside_a_test_span() {
    // A Read result: spaces, line number, tab, text.
    let result = "     5\tfn a() {}\n     6\t#[cfg(test)]\n     7\tmod tests {\n    14\t}\n    15\tfn after() {}";
    let lines = read_result_lines(result);
    assert_eq!(
        lines.iter().map(|l| l.0).collect::<Vec<_>>(),
        vec![5, 6, 7, 14, 15]
    );
    let spans = test_spans(SRC);
    let (n, bytes) = test_share(&lines, &spans);
    assert_eq!(n, 3, "lines 6, 7 and 14 are inside (6, 14)");
    let want: u32 = lines
        .iter()
        .filter(|(l, _)| (6..=14).contains(l))
        .map(|(_, b)| *b)
        .sum();
    assert_eq!(bytes, want as u64);
}

#[test]
fn grep_content_mode_splits_two_files_and_context_lines() {
    let result = "src-tauri/src/lib.rs:120:fn a() {\nsrc-tauri/src/lib.rs-121-    let x = 1;\n--\napp/__shell/helpers.js:7:window.a = 1;\n[Showing results with pagination = limit: 250]";
    let by = grep_content_by_file(result, None);
    assert_eq!(by.len(), 2);
    assert_eq!(by[0].0, "src-tauri/src/lib.rs");
    assert_eq!(
        by[0].2.iter().map(|l| l.0).collect::<Vec<_>>(),
        vec![120, 121]
    );
    assert_eq!(by[1].0, "app/__shell/helpers.js");
    assert!(by[1].2.is_empty(), "line numbers kept only for lib.rs");
    assert_eq!(
        by[0].1,
        ("src-tauri/src/lib.rs:120:fn a() {".len()
            + 1
            + "src-tauri/src/lib.rs-121-    let x = 1;".len()
            + 1) as u64
    );
    // One file: the path is omitted from the lines.
    let one = grep_content_by_file("12:foo\n13-bar", Some("/r/src-tauri/src/lib.rs"));
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].0, "/r/src-tauri/src/lib.rs");
}

#[test]
fn shell_reads_name_their_files_and_other_commands_name_none() {
    assert_eq!(
        shell_named_files("sed -n '100,200p' src-tauri/src/lib.rs"),
        vec!["src-tauri/src/lib.rs"]
    );
    assert_eq!(
        shell_named_files("grep -n \"foo\" app/__shell/helpers.js | head -80"),
        vec!["app/__shell/helpers.js"]
    );
    assert_eq!(shell_named_files("cat a.md b.md"), vec!["a.md", "b.md"]);
    assert!(shell_named_files("cargo build --manifest-path src-tauri/Cargo.toml").is_empty());
}

#[test]
fn tool_results_pair_with_their_calls_through_the_parser() {
    let lines = [
        r#"{"type":"user","timestamp":"2026-11-01T10:00:00.000Z","message":{"role":"user","content":"hello"}}"#,
        r#"{"type":"assistant","timestamp":"2026-11-01T10:00:01.000Z","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/r/src-tauri/src/lib.rs","offset":6,"limit":3}},{"type":"tool_use","id":"tu2","name":"Bash","input":{"command":"sed -n '1,5p' /r/app/main.js"}}],"usage":{"input_tokens":1,"output_tokens":1}}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:02.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"     6\t#[cfg(test)]\n     7\tmod tests {\n    14\t}"},{"type":"tool_result","tool_use_id":"tu2","content":[{"type":"text","text":"abcde"}]}]}}"#,
    ]
    .join("\n");
    let pf = parse_claude_text(&lines, "s", Thread::Main, None);
    assert_eq!(pf.reads.len(), 2);
    assert_eq!(pf.reads[0].path, "/r/src-tauri/src/lib.rs");
    assert!(!pf.reads[0].via_shell);
    assert_eq!(pf.reads[0].lines.len(), 3);
    assert_eq!(pf.reads[1].path, "/r/app/main.js");
    assert!(pf.reads[1].via_shell);
    assert_eq!(pf.reads[1].bytes, 5);
}

#[test]
fn a_real_user_message_starts_the_turn() {
    let lines = [
        r#"{"type":"user","timestamp":"2026-11-01T10:00:00.000Z","message":{"role":"user","content":"one"}}"#.to_string(),
        assistant("m1", "2026-11-01T10:00:01.000Z", 1, 1, 1, 1),
        r#"{"type":"user","timestamp":"2026-11-01T10:00:05.000Z","message":{"role":"user","content":"two"}}"#.to_string(),
        assistant("m2", "2026-11-01T10:00:06.000Z", 1, 1, 1, 1),
        assistant("m3", "2026-11-01T10:00:07.000Z", 1, 1, 1, 1),
    ]
    .join("\n");
    let mut p = ClaudeParser::new(false);
    p.feed(&lines);
    assert_eq!(p.turn_start.0, 1);
    assert_eq!(p.calls.len() - p.turn_start.0, 2);
}

#[test]
fn heredoc_text_is_not_a_file_written() {
    assert_eq!(
        shell_write_targets("git commit -F - <<'EOF'\nrm docs/old.md\na > b.length\nEOF"),
        Vec::<String>::new()
    );
    assert_eq!(
        shell_write_targets("cat > notes.md <<EOF\nmv a.rs b.rs\nEOF\nrm c.md"),
        ["c.md", "notes.md"]
    );
}

#[test]
fn an_injected_record_does_not_restart_the_turn() {
    let user = |extra: &str, text: &str| {
        format!(
            r#"{{"type":"user"{extra},"timestamp":"2026-11-01T10:00:00.000Z","message":{{"role":"user","content":"{text}"}}}}"#
        )
    };
    let starts = |second: String| {
        let mut p = ClaudeParser::new(false);
        let call = |id| assistant(id, "2026-11-01T10:00:01.000Z", 1, 1, 1, 1);
        p.feed(&[user("", "one"), call("m1"), second, call("m2")].join("\n"));
        p.turn_start.0
    };
    assert_eq!(starts(user(r#","isMeta":true"#, "note")), 0);
    assert_eq!(starts(user(r#","isCompactSummary":true"#, "summary")), 0);
    assert_eq!(starts(user("", "[Request interrupted by user]")), 0);
    // A finished background task does begin a turn.
    assert_eq!(
        starts(user("", "<task-notification>done</task-notification>")),
        1
    );
}

fn raw(at: i64, model: &str, context: u64, cache_read: u64, output: u64) -> RawCall {
    RawCall {
        key: format!("k{at}"),
        at_ms: at,
        model: model.into(),
        context,
        input: context - cache_read,
        cache_read,
        cache_creation: 0,
        output,
        reasoning: None,
        attribution: None,
    }
}

struct NoSpans;
impl SpanSource for NoSpans {
    fn spans_at(&mut self, _: i64) -> Option<Arc<Vec<(u32, u32)>>> {
        None
    }
}

fn session(id: &str, thread: Thread, calls: Vec<RawCall>) -> Arc<ParsedFile> {
    Arc::new(ParsedFile {
        provider: "claude",
        session_id: id.into(),
        thread: Some(thread),
        calls,
        ..Default::default()
    })
}

#[test]
fn nearest_rank_percentiles_on_a_small_fixed_set() {
    let v: Vec<u64> = (1..=10).map(|n| n * 10).collect();
    assert_eq!(nearest_rank(&v, 50.0), 50);
    assert_eq!(nearest_rank(&v, 90.0), 90);
    assert_eq!(nearest_rank(&v, 99.0), 100);
    assert_eq!(nearest_rank(&v, 1.0), 10);
    assert_eq!(nearest_rank(&[], 50.0), 0);
}

#[test]
fn attribution_splits_a_window_across_its_items_and_leaves_the_rest_to_chat() {
    let windows = vec![
        ClaimWindow {
            from_ms: 100,
            to_ms: 200,
            kind: "approved".into(),
            ids: vec!["a".into(), "b".into()],
        },
        ClaimWindow {
            from_ms: 300,
            to_ms: 301,
            kind: "approved".into(),
            ids: vec![],
        },
    ];
    assert_eq!(
        attribute(&windows, 150),
        Attribution::Items(vec!["a".into(), "b".into()])
    );
    assert_eq!(attribute(&windows, 250), Attribution::Chat);
    assert_eq!(
        attribute(&windows, 300),
        Attribution::Chat,
        "empty ids is no item"
    );
    assert_eq!(attribute(&windows, 50), Attribution::Chat);

    let main = session(
        "s1",
        Thread::Main,
        vec![
            raw(110, "m", 1000, 800, 10),
            raw(150, "m", 2000, 1800, 20),
            raw(250, "m", 3000, 2800, 30),
        ],
    );
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![main],
            windows: Some(windows),
            include_calls: true,
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let s = &report.sessions[0];
    assert_eq!(s.calls, 3);
    assert_eq!(s.chat.calls, 1.0);
    assert_eq!(s.items.len(), 2);
    assert_eq!(s.items[0].calls, 1.0, "two calls split across two items");
    assert_eq!(s.items[0].context, 1500);
    assert_eq!(s.items[0].peak_context, 2000);
    assert_eq!(report.attribution.source, "state-mirror");
    assert_eq!(report.calls.unwrap().len(), 3);
}

#[test]
fn window_fit_floor_and_uncached_math_on_fixed_calls() {
    // Two sessions on one model. s1: 20k, 70k, 150k. s2: 30k, 40k.
    let s1 = session(
        "s1",
        Thread::Main,
        vec![
            raw(0, "m", 20_000, 0, 10),
            raw(60_000, "m", 70_000, 50_000, 20),
            raw(120_000, "m", 150_000, 100_000, 30),
        ],
    );
    let s2 = session(
        "s2",
        Thread::Main,
        vec![raw(0, "m", 30_000, 0, 5), raw(600_000, "m", 40_000, 0, 5)],
    );
    // A subagent's calls never count toward the main-thread model table.
    let sub = session("s1", Thread::Subagent, vec![raw(5, "m", 999_999, 0, 1)]);
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![s1, s2, sub],
            instruction_bytes: vec![InstructionFile {
                path: "CLAUDE.md".into(),
                bytes: 9,
            }],
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    assert_eq!(report.attribution.source, "unavailable");
    let m = &report.constrained.by_model[0];
    assert_eq!(m.calls, 5);
    assert_eq!(m.sessions, 2);
    assert_eq!(m.context.peak, 150_000);
    assert_eq!(
        m.context.p50, 40_000,
        "rank ceil(0.5*5)=3 of 20,30,40,70,150"
    );
    assert_eq!(m.context.p90, 150_000);
    assert_eq!(m.fits["32k"], 0.4, "20k and 30k of five calls");
    assert_eq!(m.fits["64k"], 0.6);
    assert_eq!(m.fits["128k"], 0.8);
    assert_eq!(m.fits["200k"], 1.0);
    assert_eq!(m.sessions_fit["64k"], 0.5, "s2 peaks at 40k, s1 at 150k");
    assert_eq!(m.sessions_fit["200k"], 1.0);
    assert_eq!(m.floor.min, 20_000);
    assert_eq!(m.floor.max, 30_000);
    assert_eq!(m.floor.p50, 20_000);
    // uncached per call: 20k, 20k, 50k, 30k, 40k
    assert_eq!(m.uncached_per_call.p50, 30_000);
    // cache hit: (0+50k+100k+0+0) / (20+70+150+30+40)k
    assert_eq!(m.cache_hit_share, 0.4839);
    // gaps within a turn: 60s, 60s; the 10-minute gap is a new turn
    assert_eq!(m.gap_ms.p50, 60_000);
    assert_eq!(m.output_per_call.p50, 10);
    assert_eq!(report.constrained.instruction_bytes[0].bytes, 9);
    // The subagent still has its own session row.
    assert!(report.sessions.iter().any(|s| s.thread == Thread::Subagent));
}

#[test]
fn since_and_session_filters_limit_the_report() {
    let a = session(
        "a",
        Thread::Main,
        vec![raw(100, "m", 1, 0, 1), raw(300, "m", 1, 0, 1)],
    );
    let b = session("b", Thread::Main, vec![raw(300, "m", 1, 0, 1)]);
    let mk = |since, filter| {
        build_report(
            ReportInput {
                root: "/r",
                files: vec![a.clone(), b.clone()],
                since_ms: since,
                session_filter: filter,
                ..Default::default()
            },
            &mut NoSpans,
            None,
        )
    };
    assert_eq!(
        mk(Some(200), None)
            .sessions
            .iter()
            .map(|s| s.calls)
            .sum::<usize>(),
        2
    );
    assert_eq!(
        mk(None, Some(("claude".into(), "b".into()))).sessions.len(),
        1
    );
}

struct FixedSpans(Vec<(u32, u32)>);
impl SpanSource for FixedSpans {
    fn spans_at(&mut self, _: i64) -> Option<Arc<Vec<(u32, u32)>>> {
        Some(Arc::new(self.0.clone()))
    }
}

#[test]
fn lib_rs_reads_report_test_lines_and_bytes_and_shell_reads_stay_apart() {
    let pf = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Main),
        calls: vec![raw(1, "m", 1, 0, 1)],
        reads: vec![
            ReadEvent {
                key: String::new(),
                path: "/r/src-tauri/src/lib.rs".into(),
                bytes: 300,
                at_ms: 1,
                lines: vec![(5, 100), (8, 100), (20, 100)],
                ..Default::default()
            },
            ReadEvent {
                key: String::new(),
                path: "/r/src-tauri/src/lib.rs".into(),
                bytes: 50,
                via_shell: true,
                at_ms: 1,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![pf],
            ..Default::default()
        },
        &mut FixedSpans(vec![(6, 10)]),
        None,
    );
    let f = &report.files[0];
    assert_eq!(f.path, "src-tauri/src/lib.rs");
    assert_eq!((f.reads, f.bytes, f.via_shell_bytes), (1, 300, 50));
    assert_eq!(
        (f.lines_read, f.test_lines, f.test_bytes),
        (Some(3), Some(1), Some(100))
    );
}

// session-context-host: growth since the last claim-window edge, or since
// the first call when no window touches the session; a compaction after the
// boundary can't go negative.
#[test]
fn since_boundary_reads_the_last_claim_edge() {
    let w = |from: i64, to: i64| ClaimWindow {
        from_ms: from,
        to_ms: to,
        kind: "approved".into(),
        ids: vec!["x".into()],
    };
    let timeline = vec![
        (100, 74_000),
        (200, 230_000),
        (300, 390_000),
        (400, 525_000),
        (500, 610_000),
    ];
    // No windows: everything since the first call.
    assert_eq!(since_boundary(&timeline, &[]), (536_000, 4, 100));
    // A claim written at 250 and cleared at 350: the clear is the boundary,
    // the context there is the last call at or before it (300 → 390k).
    assert_eq!(since_boundary(&timeline, &[w(250, 350)]), (220_000, 2, 350));
    // An open claim written at 450 reads as 450..451; its start is the edge.
    assert_eq!(
        since_boundary(&timeline, &[w(250, 350), w(450, 451)]),
        (85_000, 1, 451)
    );
    // A window edge after the last call is ignored.
    assert_eq!(
        since_boundary(&timeline, &[w(250, 350), w(900, 950)]),
        (220_000, 2, 350)
    );
    // Compaction after the boundary: saturates at zero.
    let compacted = vec![(100, 74_000), (200, 900_000), (300, 137_000)];
    assert_eq!(since_boundary(&compacted, &[w(150, 250)]), (0, 1, 250));
    assert_eq!(since_boundary(&[], &[]), (0, 0, 0));
}

// status-session-context-report: a session cut at its claim edges and
// compactions, each stretch carrying the fresh-session counterfactual.
#[test]
fn stretches_cut_at_claim_edges_and_compactions() {
    let rc = |at: i64, ctx: u64, read: u64, out: u64| RawCall {
        key: format!("k{at}"),
        at_ms: at,
        model: "m".into(),
        context: ctx,
        cache_read: read,
        output: out,
        ..Default::default()
    };
    let calls = vec![
        rc(100, 74_000, 0, 10),
        rc(200, 230_000, 229_000, 10),
        rc(300, 390_000, 389_000, 10),
        rc(400, 900_000, 899_000, 10),
        rc(500, 137_000, 136_000, 10), // compaction: under half the previous
        rc(600, 363_000, 362_000, 10),
    ];
    let refs: Vec<&RawCall> = calls.iter().collect();
    let w = |from: i64, to: i64, kind: &str| ClaimWindow {
        from_ms: from,
        to_ms: to,
        kind: kind.into(),
        ids: vec!["x".into()],
    };
    // An approval claim opened at 250 and cleared at 350, then an open claim
    // at 550 (to = from + 1, so no closing edge).
    let out = stretches(&refs, &[w(250, 350, "approved"), w(550, 551, "feedback")]);
    let kinds: Vec<&str> = out.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "start",
            "claim-opened",
            "claim-closed",
            "compaction",
            "claim-opened"
        ]
    );
    // start: calls at 100 and 200, context at the floor, no excess.
    assert_eq!(
        (out[0].calls, out[0].context_at, out[0].excess_over_floor),
        (2, 74_000, 0)
    );
    // opened at 250: the call at 300; context at the boundary is the last
    // call at or before it (200 -> 230k); excess = 1 x (230k - 74k).
    assert_eq!(
        (out[1].calls, out[1].context_at, out[1].excess_over_floor),
        (1, 230_000, 156_000)
    );
    // closed at 350: the call at 400; context at the boundary 390k.
    assert_eq!(
        (out[2].calls, out[2].context_at, out[2].excess_over_floor),
        (1, 390_000, 316_000)
    );
    // compaction at 500: context is the post-compaction call's, 137k.
    assert_eq!(
        (out[3].calls, out[3].context_at, out[3].excess_over_floor),
        (1, 137_000, 63_000)
    );
    assert_eq!(out[3].ids, Vec::<String>::new());
    // opened at 550: the call at 600; context at 500 -> 137k.
    assert_eq!(
        (
            out[4].calls,
            out[4].context_at,
            out[4].claim_kind.as_deref()
        ),
        (1, 137_000, Some("feedback"))
    );
    assert_eq!(out[4].ids, vec!["x".to_string()]);
    assert_eq!(out[1].cache_read, 389_000);
    assert_eq!(out[0].output, 20);
    assert!(stretches(&[], &[]).is_empty());
}

#[test]
fn the_sample_line_names_the_turn() {
    let s = Sample {
        provider: "codex",
        session: "abc".into(),
        model: "gpt-6-astra".into(),
        tokens: 79324,
        turn_calls: 3,
        turn_output: 400,
        cache_read: 123456,
        compactions: 1,
        floor: 18200,
        quota_windows: vec![(Some(300), Some(7.0)), (Some(10080), Some(43.0))],
        ..Default::default()
    };
    assert_eq!(
        format_sample(&s),
        "op=sample provider=codex session=abc model=gpt-6-astra tokens=79324 turnCalls=3 turnOutput=400 cacheRead=123456 compactions=1 floor=18200 quota5hPct=7 quotaWeeklyPct=43"
    );
    let monthly = Sample {
        provider: "codex",
        quota_windows: vec![(Some(43200), Some(63.0))],
        ..Default::default()
    };
    assert!(format_sample(&monthly).ends_with("quotaMonthlyPct=63"));
    let missing_minutes = Sample {
        quota_windows: vec![(None, Some(63.0))],
        ..Default::default()
    };
    assert!(!format_sample(&missing_minutes).contains("Pct="));
    let sub = Sample {
        subagent: true,
        agents: 2,
        provider: "claude",
        session: "s".into(),
        ..Default::default()
    };
    assert!(format_sample(&sub).starts_with("op=sample provider=claude thread=subagent session=s"));
    assert!(format_sample(&sub).ends_with("agents=2"));
}

#[test]
fn the_tail_reader_returns_only_whole_new_lines() {
    let dir = std::env::temp_dir().join(format!("ta-tail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("s.jsonl");
    std::fs::write(&p, "one\ntwo\npart").unwrap();
    let (text, off, reset) = read_tail(&p, 0).unwrap();
    assert_eq!((text.as_str(), off, reset), ("one\ntwo\n", 8, false));
    std::fs::write(&p, "one\ntwo\npartial\nthree\n").unwrap();
    let (text, off, _) = read_tail(&p, 8).unwrap();
    assert_eq!(text, "partial\nthree\n");
    assert_eq!(off, 22);
    std::fs::write(&p, "x\n").unwrap();
    let (_, _, reset) = read_tail(&p, 22).unwrap();
    assert!(reset, "a shorter file starts over");
    let _ = std::fs::remove_dir_all(&dir);
}

// token-accounting-status-explains-columns: files rows carry the size on disk.
fn report_for(root: &str, path: &str) -> Report {
    let pf = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Main),
        reads: vec![ReadEvent {
            key: String::new(),
            path: path.into(),
            bytes: 5,
            at_ms: 1,
            ..Default::default()
        }],
        ..Default::default()
    });
    build_report(
        ReportInput {
            root,
            files: vec![pf],
            ..Default::default()
        },
        &mut NoSpans,
        None,
    )
}

#[test]
fn a_files_row_serializes_size_bytes_and_null_when_missing() {
    let dir = std::env::temp_dir().join(format!("bram-ta-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), b"12345").unwrap();
    let root = dir.to_string_lossy().into_owned();
    let present = report_for(&root, "a.txt");
    assert_eq!(
        serde_json::to_value(&present.files[0]).unwrap()["sizeBytes"],
        5
    );
    let missing = report_for(&root, "gone.txt");
    let v = serde_json::to_value(&missing.files[0]).unwrap();
    assert!(v.get("sizeBytes").is_some_and(|s| s.is_null()));
    let _ = std::fs::remove_dir_all(&dir);
}

fn call_at(at_ms: i64, context: u64) -> RawCall {
    RawCall {
        at_ms,
        model: "m".into(),
        context,
        ..Default::default()
    }
}

#[test]
fn a_files_row_splits_main_and_subagent_reads_and_counts_sessions() {
    let main_a = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "a".into(),
        thread: Some(Thread::Main),
        calls: vec![call_at(1000, 10), call_at(2000, 10)],
        reads: vec![
            read_at("/r/x.rs", 100, 5, false, None),
            read_at("/r/x.rs", 50, 5, false, None),
        ],
        ..Default::default()
    });
    let sub_a = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "a".into(),
        thread: Some(Thread::Subagent),
        agent_id: Some("g".into()),
        reads: vec![read_at("/r/x.rs", 400, 5, false, None)],
        ..Default::default()
    });
    let main_b = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "b".into(),
        thread: Some(Thread::Main),
        calls: vec![call_at(500, 10)],
        reads: vec![read_at("/r/x.rs", 30, 5, false, None)],
        ..Default::default()
    });
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![main_a, sub_a, main_b],
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let f = &report.files[0];
    assert_eq!(f.path, "x.rs");
    assert_eq!((f.reads, f.bytes), (4, 580));
    assert_eq!((f.main_reads, f.main_bytes), (3, 180));
    assert_eq!((f.subagent_reads, f.subagent_bytes), (1, 400));
    assert_eq!(f.sessions, 2, "a's subagent counts for a");
    assert_eq!(f.max_session_bytes, 550, "a: 150 main + 400 subagent");
    let range = report.range.unwrap();
    assert_eq!((range.from_ms, range.to_ms), (500, 2000));
    let v = serde_json::to_value(f).unwrap();
    assert_eq!(v["mainReads"], 3);
    assert_eq!(v["maxSessionBytes"], 550);
}

#[test]
fn a_replayed_tool_result_is_one_read() {
    // Resumed transcripts repeat earlier records; a tool call is one read.
    let use_line = r#"{"type":"assistant","message":{"id":"m","model":"x","content":[{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"/r/a.rs"}}]}}"#;
    let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":"     1\thello"}]}}"#;
    let text = [use_line, result, result].join("\n");
    let pf = parse_claude_text(&text, "s", Thread::Main, None);
    assert_eq!(pf.reads.len(), 1);
}

#[test]
fn floor_parts_add_up_to_the_floor() {
    // 81k floor, 18k native, 45,000 bytes of conventions (11,250 tokens).
    let native = Some(NativeFloor {
        p50: 18_000,
        sessions: 4,
    });
    let p = floor_parts(81_000, native, "same model", 45_000);
    assert_eq!(p.conventions.approx_tokens, 11_250);
    assert_eq!(p.project, Some(81_000 - 18_000 - 11_250));
    // Parts never go negative when the estimate overshoots.
    let small = floor_parts(
        20_000,
        Some(NativeFloor {
            p50: 18_000,
            sessions: 1,
        }),
        "same model",
        45_000,
    );
    assert_eq!(small.project, Some(0));
    // Without a native measurement there is no remainder to name.
    let none = floor_parts(81_000, None, "not measured", 45_000);
    assert_eq!(none.project, None);
    assert_eq!(none.native_basis, "not measured");
}

#[test]
fn native_floor_prefers_the_model_then_the_provider() {
    let s = |provider: &str, model: &str, context: u64| NativeSample {
        provider: provider.into(),
        model: model.into(),
        context,
    };
    let samples = vec![
        s("claude", "a", 10_000),
        s("claude", "a", 20_000),
        s("claude", "a", 30_000),
        s("claude", "b", 50_000),
        s("codex", "g", 7_000),
    ];
    let (n, basis) = native_floor(&samples, "claude", "a");
    assert_eq!((n.unwrap().p50, basis), (20_000, "same model"));
    let (n, basis) = native_floor(&samples, "claude", "c");
    let n = n.unwrap();
    assert_eq!(
        (n.p50, n.sessions, basis),
        (20_000, 4, "same provider, other models")
    );
    let (n, basis) = native_floor(&samples, "opencode", "z");
    assert_eq!((n, basis), (None, "not measured"));
}

#[test]
fn the_model_row_carries_floor_parts_and_the_report_serializes_them() {
    let pf = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Main),
        calls: vec![call_at(1, 81_000)],
        ..Default::default()
    });
    let mut conv = BTreeMap::new();
    conv.insert("claude".to_string(), 44_000u64);
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![pf],
            native_samples: vec![NativeSample {
                provider: "claude".into(),
                model: "m".into(),
                context: 18_000,
            }],
            conventions_bytes: conv,
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let v = serde_json::to_value(&report.constrained.by_model[0]).unwrap();
    let fp = &v["floorParts"];
    assert_eq!(fp["native"]["p50"], 18_000);
    assert_eq!(fp["nativeBasis"], "same model");
    assert_eq!(fp["conventions"]["approxTokens"], 11_000);
    assert_eq!(fp["project"], 52_000);
}

#[test]
fn every_agents_conventions_and_instruction_files_are_sized() {
    let dir = ledger_dir("conventions");
    let rules = dir.join(".agents").join("rules");
    std::fs::create_dir_all(&rules).unwrap();
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    let write = |rel: &str, text: &str| std::fs::write(dir.join(rel), text).unwrap();
    write("CLAUDE.md", "@.claude/bram-conventions.md");
    write(".claude/bram-conventions.md", "123456");
    write(
        ".agents/rules/bram-conventions-1.md",
        "trigger: always_on\n123",
    );
    write(
        ".agents/rules/bram-conventions-2.md",
        "trigger: always_on\n12",
    );
    write(".agents/rules/mine.md", "trigger: always_on\n1");
    write(".agents/rules/on-request.md", "trigger: manual\n1");
    write("GEMINI.md", "1234");
    let sizes = conventions_bytes(&dir);
    let of = |p: &str| sizes.get(p).copied();
    assert_eq!(
        (of("claude"), of("codex"), of("opencode"), of("antigravity")),
        (Some(6), Some(0), Some(6), Some(43))
    );
    let files: Vec<String> = instruction_files(&dir)
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(
        files,
        [
            ".agents/rules/bram-conventions-1.md",
            ".agents/rules/bram-conventions-2.md",
            ".agents/rules/mine.md",
            ".claude/bram-conventions.md",
            "CLAUDE.md",
            "GEMINI.md",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_bram_marker_block_is_the_text_between_the_markers() {
    let t = "intro\n<!-- bram:start -->\nabc\n<!-- bram:end -->\ntail";
    assert_eq!(
        bram_marker_block(t),
        Some("<!-- bram:start -->\nabc\n<!-- bram:end -->")
    );
    assert_eq!(bram_marker_block("no markers"), None);
}

// --- the ledger -------------------------------------------------------------

fn ledger_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("bram-ledger-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn tool_use(id: &str, ts: &str, tool_id: &str, file: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","message":{{"id":"{id}","model":"claude-opus-5-5","content":[{{"type":"tool_use","id":"{tool_id}","name":"Read","input":{{"file_path":"{file}"}}}}],"usage":{{"input_tokens":1,"cache_read_input_tokens":10,"cache_creation_input_tokens":0,"output_tokens":5}}}}}}"#
    )
}

fn tool_result(ts: &str, tool_id: &str, text: &str) -> String {
    format!(
        r#"{{"type":"user","timestamp":"{ts}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{tool_id}","content":"{text}"}}]}}}}"#
    )
}

fn append(path: &Path, lines: &[String]) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
}

fn claude_source(dir: &Path) -> Source {
    Source::ClaudeMain {
        id: "sess1".into(),
        path: dir.join("sess1.jsonl"),
    }
}

fn report_from(ledger: &Ledger) -> Report {
    build_report(
        ReportInput {
            root: "/r",
            files: ledger.load(None),
            ..Default::default()
        },
        &mut NoSpans,
        None,
    )
}

fn count(ledger: &Ledger, table: &str) -> i64 {
    ledger
        .conn
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_call_ingested_twice_is_stored_once() {
    let dir = ledger_dir("twice");
    let src = claude_source(&dir);
    append(
        src.path(),
        &[
            assistant("msg_1", "2026-11-01T10:00:00.000Z", 2, 100, 50, 10),
            assistant("msg_2", "2026-11-01T10:00:09.000Z", 3, 200, 0, 7),
        ],
    );
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    let first = ledger.ingest_sources(&[src.clone()], None);
    assert_eq!((first.calls_inserted, first.sources), (2, 1));
    // Forget how far the file was read: every record is seen again.
    ledger.conn.execute("DELETE FROM sources", []).unwrap();
    let again = ledger.ingest_sources(&[src.clone()], None);
    assert_eq!((again.calls_inserted, again.skipped), (0, 2));
    assert_eq!(count(&ledger, "calls"), 2);
    // Untouched file: not even read.
    let third = ledger.ingest_sources(&[src], None);
    assert_eq!((third.sources, third.unchanged), (0, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_source_deleted_after_ingest_still_counts_in_the_report() {
    let dir = ledger_dir("deleted");
    let src = claude_source(&dir);
    append(
        src.path(),
        &[
            tool_use("msg_1", "2026-11-01T10:00:00.000Z", "tu1", "/r/a.txt"),
            tool_result("2026-11-01T10:00:01.000Z", "tu1", "hello"),
            assistant("msg_2", "2026-11-01T10:00:09.000Z", 3, 200, 0, 7),
        ],
    );
    let db = dir.join("l.db");
    let before = {
        let mut ledger = Ledger::open(&db).unwrap();
        ledger.ingest_sources(&[src.clone()], None);
        serde_json::to_value(report_from(&ledger)).unwrap()
    };
    std::fs::remove_file(src.path()).unwrap();
    // A later pass finds nothing on disk and changes nothing.
    let mut ledger = Ledger::open(&db).unwrap();
    let st = ledger.ingest_sources(&[], None);
    assert_eq!(st.inserted(), 0);
    let after = serde_json::to_value(report_from(&ledger)).unwrap();
    assert_eq!(after["sessions"][0]["calls"], 2);
    assert_eq!(after["files"][0]["path"], "a.txt");
    let strip = |mut v: serde_json::Value| {
        v.as_object_mut().unwrap().remove("ms");
        v
    };
    assert_eq!(strip(before), strip(after));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_incremental_pass_inserts_only_the_new_lines_and_resumes_a_pending_read() {
    let dir = ledger_dir("incr");
    let src = claude_source(&dir);
    append(
        src.path(),
        &[
            assistant("msg_1", "2026-11-01T10:00:00.000Z", 2, 100, 50, 10),
            // A read whose result has not been written yet.
            tool_use("msg_2", "2026-11-01T10:00:05.000Z", "tu1", "/r/a.txt"),
        ],
    );
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    let first = ledger.ingest_sources(&[src.clone()], None);
    assert_eq!((first.calls_inserted, first.reads_inserted), (2, 0));
    append(
        src.path(),
        &[
            tool_result("2026-11-01T10:00:06.000Z", "tu1", "hello"),
            assistant("msg_3", "2026-11-01T10:00:09.000Z", 3, 200, 0, 7),
        ],
    );
    let second = ledger.ingest_sources(&[src], None);
    assert_eq!(
        (second.calls_inserted, second.reads_inserted, second.skipped),
        (1, 1, 0),
        "only the appended lines are read"
    );
    assert_eq!(count(&ledger, "calls"), 3);
    assert_eq!(count(&ledger, "reads"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_streamed_message_split_across_passes_keeps_the_last_usage_and_first_time() {
    let dir = ledger_dir("stream");
    let src = claude_source(&dir);
    append(
        src.path(),
        &[assistant(
            "msg_1",
            "2026-11-01T10:00:00.000Z",
            2,
            100,
            50,
            10,
        )],
    );
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    append(
        src.path(),
        &[assistant(
            "msg_1",
            "2026-11-01T10:00:01.000Z",
            2,
            100,
            50,
            430,
        )],
    );
    ledger.ingest_sources(&[src], None);
    let pf = ledger.load(None);
    assert_eq!(pf[0].calls.len(), 1);
    assert_eq!(pf[0].calls[0].output, 430);
    assert_eq!(pf[0].calls[0].at_ms, t("2026-11-01T10:00:00.000Z"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_shrank_is_read_again_from_the_start() {
    let dir = ledger_dir("shrunk");
    let src = claude_source(&dir);
    append(
        src.path(),
        &[
            assistant("msg_1", "2026-11-01T10:00:00.000Z", 2, 100, 50, 10),
            assistant("msg_2", "2026-11-01T10:00:09.000Z", 3, 200, 0, 7),
        ],
    );
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    std::fs::write(
        src.path(),
        assistant("msg_9", "2026-11-02T10:00:00.000Z", 1, 1, 1, 1) + "\n",
    )
    .unwrap();
    let st = ledger.ingest_sources(&[src], None);
    assert_eq!(
        st.calls_inserted, 1,
        "msg_9 is new; the old two stay stored"
    );
    assert_eq!(count(&ledger, "calls"), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_report_from_the_ledger_equals_the_report_from_the_file() {
    let dir = ledger_dir("same");
    let src = claude_source(&dir);
    let lines = [
        assistant("msg_1", "2026-11-01T10:00:00.000Z", 2, 100, 50, 10),
        tool_use(
            "msg_2",
            "2026-11-01T10:00:05.000Z",
            "tu1",
            "/r/src-tauri/src/lib.rs",
        ),
        tool_result(
            "2026-11-01T10:00:06.000Z",
            "tu1",
            "     1\\tfn a() {}\\n     2\\tfn b() {}",
        ),
        assistant("msg_3", "2026-11-01T10:00:09.000Z", 3, 200, 0, 7),
    ];
    append(src.path(), &lines);
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    let from_ledger = serde_json::to_value(report_from(&ledger)).unwrap();
    let text = std::fs::read_to_string(src.path()).unwrap();
    let direct = build_report(
        ReportInput {
            root: "/r",
            files: vec![Arc::new(parse_claude_text(
                &text,
                "sess1",
                Thread::Main,
                None,
            ))],
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let mut direct = serde_json::to_value(direct).unwrap();
    let mut from_ledger = from_ledger;
    for v in [&mut direct, &mut from_ledger] {
        v.as_object_mut().unwrap().remove("ms");
    }
    assert_eq!(direct, from_ledger);
    // The wire shape: the pre-ledger fields, plus the coverage fields (token-accounting-files-one-row-per-file).
    let mut keys: Vec<&str> = from_ledger
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "attribution",
            "constrained",
            "coverage",
            "cwdUnknownReads",
            "elsewhere",
            "files",
            "filesTotal",
            "providerRanges",
            "providers",
            "range",
            "root",
            "sessions"
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_codex_rollout_read_in_two_passes_matches_one_pass() {
    let dir = ledger_dir("codex");
    let (path, src) = codex_rollout(&dir, "rollout-x.jsonl");
    let first = [
        CX_META.to_string(),
        CX_CTX.to_string(),
        codex_count("2026-11-09T15:00:05.000Z", 2, 1000, 900, 800, 100),
    ];
    let second = [
        codex_count("2026-11-09T15:00:05.500Z", 3, 1000, 900, 800, 100),
        codex_count("2026-11-09T15:00:09.000Z", 4, 2400, 1300, 1200, 100),
    ];
    append(&path, &first);
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    append(&path, &second);
    ledger.ingest_sources(&[src], None);
    let whole = parse_codex_text(&std::fs::read_to_string(&path).unwrap(), "fallback");
    let got = ledger.load(None);
    assert_eq!(got[0].session_id, whole.session_id);
    assert_eq!(got[0].calls.len(), whole.calls.len());
    assert_eq!(got[0].calls[1].model, "gpt-5.5");
    assert_eq!(
        got[0].calls.iter().map(|c| c.context).collect::<Vec<_>>(),
        whole.calls.iter().map(|c| c.context).collect::<Vec<_>>()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn old_calls_are_stamped_from_the_claims_and_young_ones_are_left_to_report_time() {
    let dir = ledger_dir("stamp");
    let src = claude_source(&dir);
    let now = crate::unix_now_ms();
    let old = format_iso_utc_ms(now - 3_600_000);
    let young = format_iso_utc_ms(now - 1_000);
    append(
        src.path(),
        &[
            assistant("msg_old", &old, 1, 1, 0, 1),
            assistant("msg_new", &young, 1, 1, 0, 1),
        ],
    );
    let claims = claims_db();
    claims
        .execute(
            "INSERT INTO claims VALUES (?1, ?2, 'approved', '[\"item-a\"]')",
            rusqlite::params![now - 4_000_000, now + 10],
        )
        .unwrap();
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src], Some(&claims));
    let pf = ledger.load(None);
    let by = |k: &str| {
        pf[0]
            .calls
            .iter()
            .find(|c| c.key == k)
            .unwrap()
            .attribution
            .clone()
    };
    assert_eq!(
        by("msg_old"),
        Some(Attribution::Items(vec!["item-a".into()]))
    );
    assert_eq!(by("msg_new"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn claims_db() -> rusqlite::Connection {
    let claims = rusqlite::Connection::open_in_memory().unwrap();
    claims
        .execute_batch(
            "CREATE TABLE claims (written_at_ms INTEGER, cleared_at_ms INTEGER, kind TEXT, ids TEXT);",
        )
        .unwrap();
    claims
}

fn attribution_of(ledger: &Ledger, key: &str) -> Option<Attribution> {
    ledger
        .load(None)
        .iter()
        .flat_map(|f| f.calls.iter())
        .find(|c| c.key == key)
        .unwrap()
        .attribution
        .clone()
}

#[test]
fn a_call_inside_an_open_claim_stays_unstamped_until_the_claim_clears() {
    let dir = ledger_dir("openclaim");
    let src = claude_source(&dir);
    let now = crate::unix_now_ms();
    let before = format_iso_utc_ms(now - 5_000_000);
    let inside = format_iso_utc_ms(now - 3_600_000);
    append(
        src.path(),
        &[
            assistant("msg_before", &before, 1, 1, 0, 1),
            assistant("msg_inside", &inside, 1, 1, 0, 1),
        ],
    );
    let claims = claims_db();
    claims
        .execute(
            "INSERT INTO claims VALUES (?1, NULL, 'approved', '[\"item-a\"]')",
            [now - 4_000_000],
        )
        .unwrap();
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src], Some(&claims));
    assert_eq!(
        attribution_of(&ledger, "msg_before"),
        Some(Attribution::Chat)
    );
    assert_eq!(attribution_of(&ledger, "msg_inside"), None);
    // the second route, a report mid-turn, must not stamp it either
    ledger.stamp_pending(Some(&claims));
    assert_eq!(attribution_of(&ledger, "msg_inside"), None);
    claims
        .execute("UPDATE claims SET cleared_at_ms = ?1", [now - 3_000_000])
        .unwrap();
    ledger.stamp_pending(Some(&claims));
    assert_eq!(
        attribution_of(&ledger, "msg_inside"),
        Some(Attribution::Items(vec!["item-a".into()]))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stamp_pending_stamps_old_unstamped_calls_and_skips_young_ones() {
    let dir = ledger_dir("pending");
    let src = claude_source(&dir);
    let now = crate::unix_now_ms();
    append(
        src.path(),
        &[
            assistant("msg_old", &format_iso_utc_ms(now - 3_600_000), 1, 1, 0, 1),
            assistant("msg_new", &format_iso_utc_ms(now - 1_000), 1, 1, 0, 1),
        ],
    );
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src], None);
    assert_eq!(attribution_of(&ledger, "msg_old"), None);
    ledger.stamp_pending(None);
    assert_eq!(attribution_of(&ledger, "msg_old"), None, "no claims, no-op");
    let claims = claims_db();
    claims
        .execute(
            "INSERT INTO claims VALUES (?1, ?2, 'approved', '[\"item-a\"]')",
            [now - 4_000_000, now - 3_000_000],
        )
        .unwrap();
    ledger.stamp_pending(Some(&claims));
    assert_eq!(
        attribution_of(&ledger, "msg_old"),
        Some(Attribution::Items(vec!["item-a".into()]))
    );
    assert_eq!(attribution_of(&ledger, "msg_new"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_sources_names_a_claude_transcript_with_its_subagents_and_a_codex_rollout() {
    let dir = ledger_dir("sessrc");
    let main = dir.join("abc.jsonl");
    append(
        &main,
        &[assistant("m", "2026-11-01T10:00:00.000Z", 1, 1, 0, 1)],
    );
    let subs = dir.join("abc").join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    append(&subs.join("agent-7.jsonl"), &[]);
    append(&subs.join("notes.jsonl"), &[]);
    let run = subs.join("workflows").join("wf_2d687261-983");
    std::fs::create_dir_all(&run).unwrap();
    append(&run.join("agent-8.jsonl"), &[]);
    append(&run.join("journal.jsonl"), &[]);
    let mut got = session_sources("claude", &main);
    assert_eq!(
        got.len(),
        3,
        "a subagent, a workflow's agent, the main file"
    );
    let workflow = got.remove(1);
    assert!(matches!(
        workflow,
        Source::ClaudeSubagent { id, agent, .. } if id == "abc" && agent == "8"
    ));
    assert!(matches!(
        &got[0],
        Source::ClaudeSubagent { id, agent, .. } if id == "abc" && agent == "7"
    ));
    assert!(matches!(&got[1], Source::ClaudeMain { id, .. } if id == "abc"));

    let rollout = dir.join("rollout-z.jsonl");
    append(
        &rollout,
        &[r#"{"type":"session_meta","timestamp":"2026-11-09T14:59:00.000Z","payload":{"id":"cx9","cwd":"/r"}}"#.to_string()],
    );
    let got = session_sources("codex", &rollout);
    assert_eq!(got.len(), 1);
    assert!(matches!(&got[0], Source::Codex { id, .. } if id == "cx9"));
    // In Codex's own folder, a rollout comes with its subagents', which can
    // be under another day.
    let sessions = dir.join("sessions").join("2026").join("11");
    for (day, id, more) in [
        ("09", "p1", ""),
        (
            "10",
            "k1",
            r#","thread_source":"subagent","parent_thread_id":"p1""#,
        ),
        (
            "10",
            "k2",
            r#","thread_source":"subagent","parent_thread_id":"other""#,
        ),
    ] {
        std::fs::create_dir_all(sessions.join(day)).unwrap();
        append(
            &sessions.join(day).join(format!("rollout-{id}.jsonl")),
            &[format!(
                r#"{{"type":"session_meta","payload":{{"id":"{id}","cwd":"/r"{more}}}}}"#
            )],
        );
    }
    let got = session_sources("codex", &sessions.join("09").join("rollout-p1.jsonl"));
    let ids: Vec<&str> = got
        .iter()
        .map(|s| match s {
            Source::Codex { id, .. } => id.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(ids, vec!["p1", "k1"]);
    let bare = dir.join("rollout-q.jsonl");
    append(&bare, &["{}".to_string()]);
    let got = session_sources("codex", &bare);
    assert!(matches!(&got[0], Source::Codex { id, .. } if id == "rollout-q"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn codex_rollout(dir: &Path, name: &str) -> (PathBuf, Source) {
    let path = dir.join(name);
    (
        path.clone(),
        Source::Codex {
            id: "fallback".into(),
            path,
        },
    )
}

const CX_META: &str =
    r#"{"type":"session_meta","timestamp":"2026-11-09T14:59:00.000Z","payload":{"id":"cx1"}}"#;
const CX_CTX: &str = r#"{"type":"turn_context","timestamp":"2026-11-09T14:59:01.000Z","payload":{"model":"gpt-5.5"}}"#;
const CX_COMPACT: &str =
    r#"{"type":"compacted","timestamp":"2026-11-09T15:00:06.000Z","payload":{}}"#;

#[test]
fn a_codex_rollout_rewritten_in_place_keeps_old_calls_and_counters() {
    let dir = ledger_dir("cxshrink");
    let (path, src) = codex_rollout(&dir, "rollout-x.jsonl");
    append(
        &path,
        &[
            CX_META.to_string(),
            CX_CTX.to_string(),
            codex_count("2026-11-09T15:00:05.000Z", 2, 1000, 900, 800, 100),
            codex_count("2026-11-09T15:00:09.000Z", 3, 2400, 1300, 1200, 100),
            CX_COMPACT.to_string(),
            "not json".to_string(),
        ],
    );
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    assert_eq!(count(&ledger, "calls"), 2);
    // Replaced by a shorter rollout that reuses ordinals 2 and 3.
    std::fs::remove_file(&path).unwrap();
    append(
        &path,
        &[
            CX_META.to_string(),
            CX_CTX.to_string(),
            codex_count("2026-11-10T09:00:05.000Z", 2, 500, 400, 0, 20),
            CX_COMPACT.to_string(),
        ],
    );
    let st = ledger.ingest_sources(&[src], None);
    assert_eq!(st.calls_inserted, 1);
    assert_eq!(
        count(&ledger, "calls"),
        3,
        "the old two are not overwritten"
    );
    let pf = ledger.load(None);
    assert_eq!(pf[0].calls[0].context, 900, "old call keeps its own usage");
    assert_eq!(pf[0].calls[0].at_ms, t("2026-11-09T15:00:05.000Z"));
    assert_eq!(pf[0].calls[2].context, 400);
    assert_eq!(pf[0].compactions, 2, "counters add up across the rewrite");
    assert_eq!(pf[0].unreadable, 1);
    assert!(pf[0].quota.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_codex_rollout_replaced_by_identical_bytes_is_not_counted_twice() {
    let dir = ledger_dir("cxreplay");
    let (path, src) = codex_rollout(&dir, "rollout-x.jsonl");
    let lines = [
        CX_META.to_string(),
        CX_CTX.to_string(),
        codex_count("2026-11-09T15:00:05.000Z", 2, 1000, 900, 800, 100),
    ];
    append(&path, &lines);
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    std::fs::remove_file(&path).unwrap();
    append(&path, &lines);
    let st = ledger.ingest_sources(&[src], None);
    assert_eq!(st.calls_inserted, 0);
    assert_eq!(count(&ledger, "calls"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

fn opencode_db() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE session_v2 (id TEXT, parent_id TEXT, directory TEXT);
         CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, seq INTEGER,
            data TEXT, time_created INTEGER, time_updated INTEGER);
         INSERT INTO session_v2 VALUES ('ses_1', NULL, '/r');",
    )
    .unwrap();
    conn
}

fn oc_message(conn: &rusqlite::Connection, id: &str, seq: i64, data: &str, updated: i64) {
    conn.execute(
        "INSERT INTO session_message VALUES (?1, 'ses_1', 'assistant', ?2, ?3, ?4, ?4)",
        rusqlite::params![id, seq, data, updated],
    )
    .unwrap();
}

fn oc_data(output: u64) -> String {
    format!(
        r#"{{"time":{{"created":1794441583052}},"model":{{"id":"m"}},"tokens":{{"input":4,"output":{output},"cache":{{"read":10,"write":0}}}},"content":[]}}"#
    )
}

#[test]
fn opencode_rows_in_the_saved_millisecond_are_read_on_the_next_pass() {
    let dir = ledger_dir("ocms");
    let oc = opencode_db();
    let root = Path::new("/r");
    oc_message(&oc, "m1", 1, &oc_data(5), 100);
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    let first = ledger.ingest_opencode(&oc, root, None, None);
    assert_eq!(first.calls_inserted, 1);
    // a second row in the same millisecond
    oc_message(&oc, "m2", 2, &oc_data(6), 100);
    let second = ledger.ingest_opencode(&oc, root, None, None);
    assert_eq!(second.calls_inserted, 1, "same-ms row is not skipped");
    assert_eq!(count(&ledger, "calls"), 2);
    // nothing new: no write, counted unchanged
    let third = ledger.ingest_opencode(&oc, root, None, None);
    assert_eq!(
        (third.sources, third.unchanged, third.inserted()),
        (0, 1, 0)
    );
    assert!(third.trace_line().is_none());
    // a revision of m2 in the same millisecond is picked up
    oc.execute(
        "UPDATE session_message SET data = ?1 WHERE id = 'm2'",
        [oc_data(60)],
    )
    .unwrap();
    let fourth = ledger.ingest_opencode(&oc, root, None, None);
    assert_eq!(fourth.calls_inserted, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_opencode_row_does_not_force_a_rewrite_every_pass() {
    let dir = ledger_dir("ocunread");
    let oc = opencode_db();
    let root = Path::new("/r");
    oc_message(&oc, "m1", 1, &oc_data(5), 100);
    oc_message(&oc, "bad", 2, "{not json", 200);
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    let first = ledger.ingest_opencode(&oc, root, None, None);
    assert_eq!(first.sources, 1);
    for _ in 0..2 {
        let again = ledger.ingest_opencode(&oc, root, None, None);
        assert_eq!((again.sources, again.unchanged), (0, 1));
    }
    let unreadable: i64 = ledger
        .conn
        .query_row("SELECT unreadable FROM sources", [], |r| r.get(0))
        .unwrap();
    assert_eq!(unreadable, 1, "counted once, not once per pass");
    let _ = std::fs::remove_dir_all(&dir);
}

fn oc_row(conn: &rusqlite::Connection, id: &str, kind: &str, seq: i64, data: serde_json::Value) {
    conn.execute(
        "INSERT INTO session_message VALUES (?1, 'ses_1', ?2, ?3, ?4, ?5, ?5)",
        rusqlite::params![id, kind, seq, data.to_string(), seq * 100],
    )
    .unwrap();
}

/// An assistant message as 2.4.3 stores a tool step: the call and its result
/// in one `tool` block.
fn oc_tool(name: &str, input: serde_json::Value, state: serde_json::Value) -> serde_json::Value {
    let mut state = state;
    state["input"] = input;
    serde_json::json!({
        "time": {"created": 1}, "model": {"id": "m"},
        "tokens": {"input": 4, "output": 5, "cache": {"read": 10, "write": 0}},
        "content": [{"type": "tool", "id": format!("call_{name}"), "name": name,
            "state": state, "time": {"created": 1, "completed": 7}}],
    })
}

fn done(text: &str) -> serde_json::Value {
    serde_json::json!({"status": "completed", "content": [{"type": "text", "text": text}]})
}

fn activity(f: &ParsedFile) -> (Vec<(&str, u64, bool)>, Vec<&str>, Vec<&str>) {
    (
        f.reads
            .iter()
            .map(|r| (r.path.as_str(), r.bytes, r.via_shell))
            .collect(),
        f.writes.iter().map(|w| w.path.as_str()).collect(),
        f.searches.iter().map(|s| s.kind.as_str()).collect(),
    )
}

#[test]
fn an_opencode_session_records_what_it_read_wrote_and_searched() {
    let oc = opencode_db();
    oc_row(&oc, "u1", "user", 1, serde_json::json!({"text": "go"}));
    let rows = [
        oc_tool(
            "read",
            serde_json::json!({"path": "/r/a.md"}),
            done("12345"),
        ),
        oc_tool(
            "shell",
            serde_json::json!({"command": "cat b.md", "workdir": "/r/docs"}),
            done("123"),
        ),
        oc_tool(
            "grep",
            serde_json::json!({"pattern": "x"}),
            done("Found 1 matches\n/r/c.rs:\n  Line 3: x\n"),
        ),
        oc_tool("edit", serde_json::json!({"path": "/r/d.rs"}), done("ok")),
        oc_tool(
            "write",
            serde_json::json!({"path": "/r/refused.rs"}),
            serde_json::json!({"status": "error", "error": {"message": "[worklist-guard] no"}}),
        ),
        oc_tool(
            "patch",
            serde_json::json!({"patchText": "*** Begin Patch\n*** Update File: e.rs\n*** End Patch"}),
            done("Success."),
        ),
    ];
    for (i, row) in rows.into_iter().enumerate() {
        oc_row(&oc, &format!("m{i}"), "assistant", i as i64 + 2, row);
    }
    let compaction =
        |reason: &str| serde_json::json!({"status": "completed", "reason": reason, "summary": "s"});
    oc_row(&oc, "k1", "compaction", 20, compaction("auto"));

    let dir = ledger_dir("oc-activity");
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    ledger.ingest_opencode(&oc, Path::new("/r"), None, None);
    let again = ledger.ingest_opencode(&oc, Path::new("/r"), None, None);
    assert_eq!((again.unchanged, again.inserted()), (1, 0));

    let direct = opencode_parse(&oc, Path::new("/r"));
    for f in [&direct[0], ledger.load(None)[0].as_ref()] {
        assert_eq!(
            activity(f),
            (
                vec![
                    ("/r/a.md", 5, false),
                    ("b.md", 3, true),
                    ("/r/c.rs", 21, false)
                ],
                vec!["/r/d.rs", "e.rs"],
                vec!["grep"],
            )
        );
        assert_eq!(f.reads[1].cwd.as_deref(), Some("/r/docs"));
        assert_eq!((f.calls.len(), f.turns.len(), f.compactions), (6, 1, 1));
    }
    assert_eq!(direct[0].compaction_points[0].before, 14);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_ledger_fallback_names_why_it_was_needed() {
    let dir = ledger_dir("fallback");
    // newer schema
    let newer = dir.join("newer.db");
    {
        let conn = rusqlite::Connection::open(&newer).unwrap();
        conn.pragma_update(None, "user_version", LEDGER_VERSION + 1)
            .unwrap();
    }
    assert_eq!(
        Ledger::open_checked(&newer).err(),
        Some(LedgerFallback::NewerSchema)
    );
    // a path that cannot be a database: its parent is a file
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    assert_eq!(
        Ledger::open_checked(&blocker.join("l.db")).err(),
        Some(LedgerFallback::OpenFailed)
    );
    assert_eq!(
        LedgerFallback::NewerSchema.trace_fields(),
        "op=ledger-fallback reason=newer-schema"
    );
    assert_eq!(
        LedgerFallback::OpenFailed.trace_fields(),
        "op=ledger-fallback reason=open-failed"
    );
    let (_, _, stats, fb) = run(&dir, None, None, false, None, Some(&newer));
    assert!(stats.is_none());
    assert_eq!(fb, Some(LedgerFallback::NewerSchema));
    let _ = std::fs::remove_dir_all(&dir);
}

// --- Antigravity ---------------------------------------------------------

#[test]
fn agy_planner_response_is_a_call_whose_context_adds_cache_back() {
    let line = r#"{"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-11-12T21:47:06Z","input_tokens":2547,"cache_read_tokens":"19733","output_tokens":352.0,"content":"x"}"#;
    let c = agy_call(line).unwrap().unwrap();
    assert_eq!(c.key, "3");
    assert_eq!(c.input, 2547);
    assert_eq!(c.cache_read, 19733, "strings and numbers both read");
    assert_eq!(c.context, 2547 + 19733, "input excludes cache");
    assert_eq!(c.output, 352);
    assert_eq!(c.at_ms, t("2026-11-12T21:47:06Z"));
    // other record types are not calls; a broken line is an error
    let other = r#"{"step_index":2,"type":"VIEW_FILE","created_at":"2026-11-12T21:47:06Z"}"#;
    assert_eq!(agy_call(other).unwrap(), None);
    assert!(agy_call("nope").is_err());
}

#[test]
fn agy_conversation_summaries_match_the_root_and_mark_subagents() {
    let dir = std::env::temp_dir().join(format!("agy-root-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.to_string_lossy().into_owned();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE conversation_summaries (conversation_id TEXT, title TEXT, \
         workspace_uris TEXT, project_id TEXT, parent_conversation_id TEXT, nesting_depth INTEGER);",
    )
    .unwrap();
    let ins = |id: &str, uris: &str, parent: Option<&str>| {
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1,'t',?2,'p',?3,0)",
            rusqlite::params![id, uris, parent],
        )
        .unwrap();
    };
    // agy writes `file:///C:/Users/...` on Windows, not `file://C:\...`.
    let uri = if root.starts_with('/') {
        format!("file://{root}")
    } else {
        format!("file:///{}", root.replace('\\', "/"))
    };
    ins("main1", &format!(r#"["{uri}"]"#), None);
    ins("sub1", &format!(r#"["{uri}"]"#), Some("main1"));
    ins("other", r#"["file:///somewhere/else"]"#, None);
    let got = agy_conversations(&conn, &dir);
    assert_eq!(
        got,
        vec![
            AgyConversation {
                id: "main1".into(),
                parent: None
            },
            AgyConversation {
                id: "sub1".into(),
                parent: Some("main1".into())
            },
        ]
    );
    let pf = parse_antigravity_text("", "sub1", Some("main1"), &[]);
    assert_eq!(pf.thread, Some(Thread::Subagent));
    assert_eq!(pf.session_id, "main1");
    assert_eq!(pf.agent_id.as_deref(), Some("sub1"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agy_log_line_gives_a_model_label_with_its_time() {
    let line = r#"I1112 13:45:59.815853     471 model_config_manager.go:375] Propagating selected model override to backend: label="Gemini 4 Argon (Medium)""#;
    let (stamp, label) = parse_agy_selection_line(line).unwrap();
    assert_eq!(label, "Gemini 4 Argon (Medium)");
    assert_eq!(
        stamp,
        GlogStamp {
            month: 11,
            day: 12,
            hour: 13,
            minute: 45,
            second: 59,
            millis: 815
        }
    );
    assert_eq!(agy_log_year("cli-20261112_134518.log"), Some(2026));
    assert!(parse_agy_selection_line("I1112 13:45:59.8 x.go:1] something else").is_none());
}

#[test]
fn agy_step_takes_the_last_selection_at_or_before_it() {
    let sels = vec![
        ModelSelection {
            at_ms: 1000,
            label: "A".into(),
        },
        ModelSelection {
            at_ms: 2000,
            label: "B".into(),
        },
    ];
    assert_eq!(agy_model_at(&sels, 999), "unknown");
    assert_eq!(agy_model_at(&sels, 1000), "A");
    assert_eq!(agy_model_at(&sels, 2500), "B");
    let text = r#"{"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-11-12T21:47:00Z","input_tokens":5,"cache_read_tokens":0,"output_tokens":1}"#;
    let pf = parse_antigravity_text(text, "c1", None, &sels);
    assert_eq!(pf.calls.len(), 1);
    assert_eq!(pf.calls[0].model, "B");
    // Since agy 1.5.20 the record names its model; a subagent's can differ
    // from the one the user picked.
    let named = text.replacen('{', r#"{"model":"gemini-4-hydrogen-tiered-high","#, 1);
    let pf = parse_antigravity_text(&named, "c1", None, &sels);
    assert_eq!(pf.calls[0].model, "gemini-4-hydrogen-tiered-high");
}

#[test]
fn an_antigravity_transcript_records_what_it_read_wrote_and_where_it_compacted() {
    let rec = |step: u64, kind: &str, more: serde_json::Value| {
        let mut r = serde_json::json!({"step_index": step, "type": kind, "status": "DONE",
            "created_at": format!("2026-12-15T20:34:{step:02}Z")});
        for (k, v) in more.as_object().unwrap() {
            r[k] = v.clone();
        }
        r.to_string()
    };
    let reply = |step, read: u64, calls: serde_json::Value| {
        rec(
            step,
            "PLANNER_RESPONSE",
            serde_json::json!({"model": "g", "input_tokens": 1, "cache_read_tokens": read,
                "output_tokens": 1, "tool_calls": calls}),
        )
    };
    let result = |step, text: &str| rec(step, "GENERIC", serde_json::json!({"content": text}));
    let lines = vec![
        rec(0, "USER_INPUT", serde_json::json!({"content": "go"})),
        reply(
            1,
            100,
            serde_json::json!([
                {"name": "update_steps", "args": {"steps": []}},
                {"name": "read_file", "args": {"Path": "/r/a.md"}},
                {"name": "edit_file", "args": {"Path": "/r/refused.md"}},
            ]),
        ),
        result(2, "noted"),
        result(3, "12345"),
        rec(
            4,
            "GENERIC",
            serde_json::json!({"status": "ERROR", "content": "denied"}),
        ),
        reply(
            5,
            500,
            serde_json::json!([
                {"name": "write_file", "args": {"Path": "/r/b.md"}},
                {"name": "run_command", "args": {"CommandLine": "cat /r/c.md"}},
            ]),
        ),
        result(6, "ok"),
        result(7, "123"),
        rec(
            8,
            "CHECKPOINT",
            serde_json::json!({"content": "# Resuming from a compaction"}),
        ),
        reply(9, 20, serde_json::json!([])),
    ];
    let check = |f: &ParsedFile| {
        assert_eq!(
            activity(f),
            (
                vec![("/r/a.md", 5, false), ("/r/c.md", 3, true)],
                vec!["/r/b.md"],
                vec![],
            )
        );
        assert_eq!((f.calls.len(), f.turns.len(), f.compactions), (3, 1, 1));
    };
    let whole = parse_antigravity_text(&lines.join("\n"), "c1", None, &[]);
    check(&whole);
    assert_eq!(whole.compaction_points[0].before, 501);
    // A second message seconds later starts its own turn.
    let mut quick = lines.clone();
    quick.push(rec(
        10,
        "USER_INPUT",
        serde_json::json!({"content": "more"}),
    ));
    quick.push(reply(11, 30, serde_json::json!([])));
    let quick = parse_antigravity_text(&quick.join("\n"), "c1", None, &[]);
    assert_eq!(last_turn_start(&quick), (3, t("2026-12-15T20:34:10.000Z")));
    // The ledger's passes can end between a call and its result.
    let dir = ledger_dir("agy-activity");
    let path = dir.join("transcript_full.jsonl");
    let source = Source::Antigravity {
        id: "c1".into(),
        parent: None,
        path: path.clone(),
    };
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    append(&path, &lines[..3]);
    ledger.ingest_sources(std::slice::from_ref(&source), None);
    append(&path, &lines[3..]);
    ledger.ingest_sources(std::slice::from_ref(&source), None);
    check(&ledger.load(None)[0]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_reread_that_cannot_name_a_model_keeps_the_stored_one() {
    let dir = ledger_dir("agy-model");
    let mut ledger = Ledger::open(&dir.join("l.db")).unwrap();
    let text = r#"{"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-11-12T21:47:00Z","input_tokens":5}"#;
    let sel = ModelSelection {
        at_ms: 0,
        label: "A".into(),
    };
    for models in [vec![sel], vec![]] {
        let (mut f, _) = fetch_antigravity(text, &SourceState::default(), "c1", None, &models);
        f.key = "c1".into();
        ledger.store(f, 0, &mut IngestStats::default());
    }
    assert_eq!(ledger.load(None)[0].calls[0].model, "A");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agy_live_reading_is_the_named_conversations() {
    let dir = ledger_dir("agy-live");
    let source = |id: &str, age_s: u64| {
        let path = dir.join(format!("{id}.jsonl"));
        std::fs::write(&path, "{}").unwrap();
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age_s);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(at).unwrap();
        Source::Antigravity {
            id: id.into(),
            parent: None,
            path,
        }
    };
    let sources = [source("resumed", 60), source("newest", 0)];
    let picked = |named| {
        agy_live_source(&sources, named).map(|s| match s {
            Source::Antigravity { id, .. } => id.clone(),
            _ => unreachable!(),
        })
    };
    assert_eq!(picked(Some("resumed")).as_deref(), Some("resumed"));
    assert_eq!(picked(None).as_deref(), Some("newest"));
    assert_eq!(picked(Some("not written yet")), None);
    let _ = std::fs::remove_dir_all(&dir);
}

// --- token-accounting-files-one-row-per-file: shell line sets, paths, coverage

fn spec(cmd: &str, target: &str, out: &str) -> Option<LineSpec> {
    shell_line_spec(&[cmd.to_string()], target, out)
}

const LIB: &str = "src-tauri/src/lib.rs";

#[test]
fn each_shell_form_yields_its_line_set() {
    let r = |v: Vec<(u32, u32)>| Some(LineSpec::Ranges(v));
    assert_eq!(
        spec("sed -n '100,200p' src-tauri/src/lib.rs", LIB, ""),
        r(vec![(100, 200)])
    );
    assert_eq!(
        spec("sed -n \"5p\" src-tauri/src/lib.rs", LIB, ""),
        r(vec![(5, 5)])
    );
    assert_eq!(
        spec("sed -n '10,20p;40,50p' src-tauri/src/lib.rs", LIB, ""),
        r(vec![(10, 20), (40, 50)])
    );
    assert_eq!(
        spec("sed -n -e '1,3p' -e '9,12p' src-tauri/src/lib.rs", LIB, ""),
        r(vec![(1, 3), (9, 12)])
    );
    assert_eq!(
        spec("sed -n '30,+4p' src-tauri/src/lib.rs", LIB, ""),
        r(vec![(30, 34)])
    );
    assert_eq!(
        spec("sed -n '900,$p' src-tauri/src/lib.rs", LIB, ""),
        r(vec![(900, u32::MAX)])
    );
    assert_eq!(
        spec("head -n 40 src-tauri/src/lib.rs", LIB, ""),
        Some(LineSpec::Head(40))
    );
    assert_eq!(
        spec("head -25 src-tauri/src/lib.rs", LIB, ""),
        Some(LineSpec::Head(25))
    );
    assert_eq!(
        spec("tail -n 15 src-tauri/src/lib.rs", LIB, ""),
        Some(LineSpec::Tail(15))
    );
    assert_eq!(
        spec("tail -n +700 src-tauri/src/lib.rs", LIB, ""),
        r(vec![(700, u32::MAX)])
    );
    assert_eq!(
        spec("cat src-tauri/src/lib.rs", LIB, ""),
        Some(LineSpec::All)
    );
    assert_eq!(
        spec("cd /r && cat ./src-tauri/src/lib.rs", LIB, ""),
        Some(LineSpec::All)
    );
    // grep -n and rg -n: the numbers before each match.
    let out = "12:fn a()\n40:fn b()\n41-    ctx\n";
    assert_eq!(
        spec("rg -n 'fn ' src-tauri/src/lib.rs", LIB, out),
        r(vec![(12, 12), (40, 41)]
            .into_iter()
            .flat_map(|(a, b)| (a..=b).map(|n| (n, n)))
            .collect())
    );
    let multi = "src-tauri/src/lib.rs:7:x\nsrc-tauri/src/guard.rs:9:y\nsrc-tauri/src/lib.rs:8:z\n";
    assert_eq!(
        spec(
            "grep -n foo src-tauri/src/lib.rs src-tauri/src/guard.rs",
            LIB,
            multi
        ),
        r(vec![(7, 7), (8, 8)])
    );
    // A filter that only chooses among a numbered grep's lines changes nothing.
    assert_eq!(
        spec(
            "grep -n foo src-tauri/src/lib.rs | head -3",
            LIB,
            "7:a\n9:b\n"
        ),
        r(vec![(7, 7), (9, 9)])
    );
    // A grep that matches nothing is placed, with no lines.
    assert_eq!(spec("grep -n zzz src-tauri/src/lib.rs", LIB, ""), r(vec![]));
}

#[test]
fn a_command_that_cannot_say_its_lines_yields_none() {
    assert_eq!(spec("awk 'NR<5' src-tauri/src/lib.rs", LIB, ""), None);
    assert_eq!(spec("grep foo src-tauri/src/lib.rs", LIB, "foo"), None);
    assert_eq!(
        spec("sed -n '1,5p' src-tauri/src/lib.rs | head -2", LIB, ""),
        None
    );
    assert_eq!(spec("cat src-tauri/src/lib.rs | grep fn", LIB, ""), None);
    assert_eq!(
        spec("sed -n '/fn a/,/^}/p' src-tauri/src/lib.rs", LIB, ""),
        None
    );
    assert_eq!(spec("sed 's/a/b/' src-tauri/src/lib.rs", LIB, ""), None);
    assert_eq!(
        spec(
            "head -n 3 src-tauri/src/lib.rs src-tauri/src/guard.rs",
            LIB,
            ""
        ),
        None
    );
    // One unplaceable command spoils the call.
    assert_eq!(
        spec(
            "sed -n '1,5p' src-tauri/src/lib.rs; awk 1 src-tauri/src/lib.rs",
            LIB,
            ""
        ),
        None
    );
}

#[test]
fn a_codex_exec_call_with_several_commands_adds_up_their_lines() {
    let raw = r#"const rs=await Promise.allSettled([
tools.exec_command({cmd:"sed -n '10,20p' src-tauri/src/lib.rs",max_output_tokens:9000}),
tools.exec_command({cmd:"git rev-parse HEAD; sed -n '50,60p' src-tauri/src/lib.rs",max_output_tokens:9000}),
]);"#;
    let (cmds, _) = shell_call(raw);
    assert_eq!(cmds.len(), 2);
    let sp = shell_line_spec(&cmds, LIB, "").unwrap();
    assert_eq!(sp.ranges(Some(1000)), vec![(10, 20), (50, 60)]);
    // A function_call's JSON arguments.
    let (cmds, wd) = shell_call(r#"{"cmd":"head -n 5 src-tauri/src/lib.rs","workdir":"/w"}"#);
    assert_eq!(cmds, vec!["head -n 5 src-tauri/src/lib.rs"]);
    assert_eq!(wd.as_deref(), Some("/w"));
    let (cmds, _) = shell_call(r#"{"command":["bash","-lc","tail -n 3 src-tauri/src/lib.rs"]}"#);
    assert_eq!(cmds, vec!["tail -n 3 src-tauri/src/lib.rs"]);
}

#[test]
fn head_tail_and_cat_use_the_files_length() {
    assert_eq!(LineSpec::Head(40).ranges(Some(10)), vec![(1, 10)]);
    assert_eq!(LineSpec::Head(40).ranges(None), vec![(1, 40)]);
    assert_eq!(LineSpec::Tail(15).ranges(Some(100)), vec![(86, 100)]);
    assert!(LineSpec::Tail(15).ranges(None).is_empty());
    assert_eq!(LineSpec::All.ranges(Some(7)), vec![(1, 7)]);
    assert_eq!(
        LineSpec::Ranges(vec![(900, u32::MAX)]).ranges(Some(950)),
        vec![(900, 950)]
    );
    assert!(LineSpec::Ranges(vec![(900, 910)])
        .ranges(Some(100))
        .is_empty());
}

#[test]
fn the_parsers_keep_the_folder_and_the_lines_of_a_shell_read() {
    let lines = [
        r#"{"type":"user","timestamp":"2026-11-01T10:00:00.000Z","cwd":"/r/sub","message":{"role":"user","content":"hello"}}"#,
        r#"{"type":"assistant","timestamp":"2026-11-01T10:00:01.000Z","cwd":"/r/sub","message":{"id":"m1","model":"m","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"sed -n '10,12p;20p' ../src-tauri/src/lib.rs"}}],"usage":{"input_tokens":1,"output_tokens":1}}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:02.000Z","cwd":"/r/sub","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"abc"}]}}"#,
    ]
    .join("\n");
    let pf = parse_claude_text(&lines, "s", Thread::Main, None);
    assert_eq!(pf.reads.len(), 1);
    assert_eq!(pf.reads[0].cwd.as_deref(), Some("/r/sub"));
    assert_eq!(
        pf.reads[0].shell_lines,
        Some(LineSpec::Ranges(vec![(10, 12), (20, 20)]))
    );
    let codex = [
        r#"{"timestamp":"2026-11-01T10:00:00.000Z","ordinal":0,"type":"session_meta","payload":{"id":"c1","cwd":"/r"}}"#,
        r#"{"timestamp":"2026-11-01T10:00:01.000Z","ordinal":1,"type":"response_item","payload":{"type":"function_call","name":"shell_command","call_id":"k1","arguments":"{\"command\":\"cat src-tauri/src/lib.rs\",\"workdir\":\"/r/wt\"}"}}"#,
        r#"{"timestamp":"2026-11-01T10:00:02.000Z","ordinal":2,"type":"response_item","payload":{"type":"function_call_output","call_id":"k1","output":"xyz"}}"#,
    ]
    .join("\n");
    let pf = parse_codex_text(&codex, "c1");
    assert_eq!(pf.reads[0].cwd.as_deref(), Some("/r/wt"));
    assert_eq!(pf.reads[0].shell_lines, Some(LineSpec::All));
}

#[test]
fn the_spellings_of_one_file_collapse_and_other_worktrees_do_not() {
    let root = "/Users/me/bram";
    let home = Some("/Users/me");
    let p = |raw: &str, cwd: Option<&str>| resolve_read_path(raw, cwd, root, home).0;
    let mine = Resolved::Project("src-tauri/src/lib.rs".into());
    assert_eq!(p("/Users/me/bram/src-tauri/src/lib.rs", None), mine);
    assert_eq!(p("src-tauri/src/lib.rs", Some("/Users/me/bram")), mine);
    assert_eq!(p("~/bram/src-tauri/src/lib.rs", None), mine);
    assert_eq!(p("bram/src-tauri/src/lib.rs", Some("/Users/me")), mine);
    assert_eq!(
        p("../src-tauri/src/lib.rs", Some("/Users/me/bram/app")),
        mine
    );
    assert_eq!(p("lib.rs", Some("/Users/me/bram/src-tauri/src")), mine);
    assert_eq!(p("./src-tauri/src/lib.rs", Some("/Users/me/bram")), mine);
    // Not this checkout.
    assert_eq!(
        p("/Users/me/bram-453/src-tauri/src/lib.rs", None),
        Resolved::Elsewhere
    );
    assert_eq!(
        p("src-tauri/src/lib.rs", Some("/Users/me/bram-pr468")),
        Resolved::Elsewhere
    );
    assert_eq!(
        p("/tmp/scratch/wt-origin/src-tauri/src/lib.rs", None),
        Resolved::Elsewhere
    );
    // A diff prefix is not guessed at.
    assert_eq!(
        p("a/src-tauri/src/lib.rs", Some("/Users/me/bram")),
        Resolved::Elsewhere
    );
    // No folder recorded: taken from the root, and said so.
    let (r, unknown) = resolve_read_path("src-tauri/src/lib.rs", None, root, home);
    assert_eq!((r, unknown), (mine, true));
}

#[test]
fn windows_spellings_of_one_file_collapse_and_other_places_are_elsewhere() {
    let root = r"C:\Users\jon\bram";
    let home = Some(r"C:\Users\jon");
    let p = |raw: &str, cwd: Option<&str>| resolve_read_path(raw, cwd, root, home).0;
    let mine = Resolved::Project("src-tauri/src/lib.rs".into());
    assert_eq!(p(r"C:\Users\jon\bram\src-tauri\src\lib.rs", None), mine);
    assert_eq!(p(r"c:\users\jon\bram\src-tauri\src\lib.rs", None), mine);
    assert_eq!(p("C:/Users/jon/bram/src-tauri/src/lib.rs", None), mine);
    assert_eq!(p("/c/Users/jon/bram/src-tauri/src/lib.rs", None), mine);
    assert_eq!(p(r"src-tauri\src\lib.rs", Some(r"C:\Users\jon\bram")), mine);
    assert_eq!(p("lib.rs", Some(r"C:\Users\jon\bram\src-tauri\src")), mine);
    assert_eq!(
        p(r"..\src-tauri\src\lib.rs", Some(r"C:\Users\jon\bram\app")),
        mine
    );
    assert_eq!(p(r"~\bram\src-tauri\src\lib.rs", None), mine);
    assert_eq!(p("~/bram/src-tauri/src/lib.rs", None), mine);
    // Out of the root.
    assert_eq!(
        p(r"C:\Users\jon\AppData\Local\Temp\prev.md", None),
        Resolved::Elsewhere
    );
    assert_eq!(
        p(r"C:\Users\jon\bram-453\src-tauri\src\lib.rs", None),
        Resolved::Elsewhere
    );
    assert_eq!(p(r"D:\bram\x.rs", None), Resolved::Elsewhere);
    assert_eq!(
        p(r"src-tauri\src\lib.rs", Some(r"C:\Users\jon\bram-pr468")),
        Resolved::Elsewhere
    );
    // `..` never pops the drive.
    assert_eq!(p(r"C:\..\..\x.rs", None), Resolved::Elsewhere);
}

struct FixedView(Arc<CommitView>);
impl SpanSource for FixedView {
    fn spans_at(&mut self, _: i64) -> Option<Arc<Vec<(u32, u32)>>> {
        None
    }
    fn view_at(&mut self, _: i64) -> Option<Arc<CommitView>> {
        Some(self.0.clone())
    }
}

#[test]
fn a_line_read_before_an_insertion_maps_to_its_present_number_and_a_rewritten_line_is_changed() {
    // 5 lines inserted after old line 10; old lines 30-32 became 4 lines;
    // old lines 50-51 deleted.
    let diff = "@@ -10,0 +11,5 @@\n+a\n@@ -30,3 +35,4 @@\n-x\n@@ -50,2 +54,0 @@\n-y\n";
    let v = CommitView::from_diff(100, diff);
    assert_eq!(v.map(5), Some(5));
    assert_eq!(v.map(10), Some(10));
    assert_eq!(v.map(11), Some(16));
    assert_eq!(v.map(20), Some(25));
    assert_eq!(v.map(29), Some(34));
    assert_eq!(v.map(30), None);
    assert_eq!(v.map(32), None);
    assert_eq!(v.map(33), Some(39));
    assert_eq!(v.map(50), None);
    assert_eq!(v.map(51), None);
    assert_eq!(v.map(52), Some(56));
    // The sweep agrees with the single lookup.
    let mut swept = Vec::new();
    v.map_range(1, 100, |m| swept.push(m));
    let single: Vec<Option<u32>> = (1..=100).map(|l| v.map(l)).collect();
    assert_eq!(swept, single);
    let mut part = Vec::new();
    v.map_range(28, 53, |m| part.push(m));
    assert_eq!(part, single[27..53].to_vec());
}

fn lib_event(at: i64, via_shell: bool, numbers: Vec<u32>, spec: Option<LineSpec>) -> ReadEvent {
    let lines = numbers.iter().map(|n| (*n, 10)).collect();
    ReadEvent {
        path: "/r/src-tauri/src/lib.rs".into(),
        bytes: 100,
        via_shell,
        at_ms: at,
        lines,
        shell_lines: spec,
        ..Default::default()
    }
}

#[test]
fn coverage_on_a_small_fixed_file() {
    // Today's file: 30 lines; fn `hot` at 3-8, a test module at 21-30.
    let mut src = String::new();
    for i in 1..=30 {
        src.push_str(match i {
            3 => "fn hot() {\n",
            8 => "}\n",
            21 => "#[cfg(test)]\n",
            22 => "mod tests {\n",
            30 => "}\n",
            _ => "    x;\n",
        });
    }
    let now = LibRsNow {
        lines: 30,
        test_lines: 10,
        test_spans: 1,
        source: Some(Arc::new(src)),
    };
    // At read time the file had 5 more lines at the top (diff: +5 after 0)
    // and old line 12 was rewritten (old 12 -> 1 line).
    let view = CommitView::from_diff(25, "@@ -0,0 +1,5 @@\n+n\n@@ -12 +17 @@\n-o\n+n\n");
    let pf = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Main),
        reads: vec![
            // Read: old lines 1-4 are 6-9 now (3-8 is `hot`: 6,7,8 hot).
            lib_event(1, false, vec![1, 2, 3, 4], None),
            // Read again: old 2-3 (7-8 now), and the rewritten 12.
            lib_event(2, false, vec![2, 3, 12], None),
            // Shell: sed old 3-6 (8-11 now).
            lib_event(3, true, vec![], Some(LineSpec::Ranges(vec![(3, 6)]))),
            // Shell the diff can't place, and a cat of the whole file.
            lib_event(4, true, vec![], None),
            lib_event(5, true, vec![], Some(LineSpec::All)),
        ],
        ..Default::default()
    });
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![pf],
            ..Default::default()
        },
        &mut FixedView(Arc::new(view)),
        Some(now),
    );
    let c = &report.coverage[0];
    assert_eq!(c.path, LIB);
    assert_eq!(c.file_lines, 30);
    // Read: old 1-4 -> 6-9; old 2,3 -> 7,8; old 12 changed.
    assert_eq!(c.read_tool.reads, 2);
    assert_eq!(c.read_tool.distinct.lines, 4);
    // Shell: old 3-6 -> 8-11, and the cat: old 1-25 -> 6-30, minus old 12.
    assert_eq!(c.shell.reads, 3);
    assert_eq!(c.shell.placed, 2);
    assert_eq!(c.shell.unplaced, 1);
    assert_eq!(c.shell.unplaced_bytes, 100);
    assert_eq!(c.shell.distinct.lines, 24);
    // since changed: Read's old 12, the cat's old 12.
    assert_eq!(c.since_changed_line_reads, 2);
    // Lines 7, 8 and 9 were read three or more times.
    assert_eq!(c.read_3_plus, 3);
    // Lines 1-5 of today's file, and 17, were never read.
    assert_eq!(c.combined.lines, 24);
    assert_eq!(c.both.lines, 4);
    assert_eq!(c.combined.share, 0.8);
    assert_eq!(c.test.of, 10);
    assert_eq!(c.test.lines, 10);
    assert_eq!(c.non_test.of, 20);
    assert_eq!(c.non_test.lines, 14);
    // The busiest stretch is the whole file, and `hot` leads it.
    assert_eq!(c.regions[0].top_fns[0].name, "hot");
    // The test module holds only a minority of this stretch's readings, so
    // the stretch isn't labelled as inside it.
    assert_eq!(c.regions[0].module.as_deref(), None);
}

#[test]
fn the_files_row_sums_the_resolved_reads_and_names_the_elsewhere_count() {
    let mk = |path: &str, cwd: Option<&str>, via_shell: bool| ReadEvent {
        path: path.into(),
        bytes: 10,
        via_shell,
        at_ms: 5,
        cwd: cwd.map(String::from),
        ..Default::default()
    };
    let pf = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Main),
        reads: vec![
            mk("/Users/me/bram/src-tauri/src/lib.rs", None, false),
            mk("src-tauri/src/lib.rs", Some("/Users/me/bram"), true),
            mk("~/bram/src-tauri/src/lib.rs", None, true),
            mk("/Users/me/bram-453/src-tauri/src/lib.rs", None, false),
            mk("src-tauri/src/lib.rs", Some("/Users/me/bram-pr468"), true),
        ],
        ..Default::default()
    });
    let report = build_report(
        ReportInput {
            root: "/Users/me/bram",
            files: vec![pf],
            home: Some("/Users/me".into()),
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    assert_eq!(report.files.len(), 1);
    let f = &report.files[0];
    assert_eq!(f.path, LIB);
    assert_eq!((f.reads, f.shell_reads, f.via_shell_bytes), (1, 2, 20));
    assert_eq!(report.elsewhere.reads, 1);
    assert_eq!(report.elsewhere.shell_reads, 1);
    assert_eq!(report.elsewhere.paths, 2);
}

#[test]
fn an_older_ledger_reads_every_session_again() {
    let dir = ledger_dir("v4to5");
    let db = dir.join("l.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sources (source_key TEXT PRIMARY KEY, provider TEXT NOT NULL,
               session TEXT NOT NULL, thread TEXT NOT NULL, agent_id TEXT, label TEXT, path TEXT,
               size INTEGER NOT NULL DEFAULT 0, mtime_ms INTEGER NOT NULL DEFAULT 0,
               inode INTEGER NOT NULL DEFAULT 0, read_to INTEGER NOT NULL DEFAULT 0,
               unreadable INTEGER NOT NULL DEFAULT 0, compactions INTEGER NOT NULL DEFAULT 0,
               quota TEXT, state TEXT, updated_ms INTEGER NOT NULL DEFAULT 0);
             INSERT INTO sources (source_key, provider, session, thread, size, mtime_ms,
               read_to, unreadable, compactions, state)
               VALUES ('a', 'claude', 's', 'main', 100, 5, 100, 3, 2, '{}'),
                      ('b', 'opencode', 'o', 'main', 0, 0, 77, 1, 0, '{}');
             PRAGMA user_version = 4;",
        )
        .unwrap();
    }
    let ledger = Ledger::open(&db).unwrap();
    let a: (i64, i64) = ledger
        .conn
        .query_row(
            "SELECT read_to, mtime_ms FROM sources WHERE source_key = 'a'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(a, (0, -1));
    let oc: i64 = ledger
        .conn
        .query_row(
            "SELECT read_to FROM sources WHERE source_key = 'b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(oc, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn is_lib_rs_accepts_both_slash_spellings() {
    assert!(is_lib_rs("src-tauri/src/lib.rs"));
    assert!(is_lib_rs(r"C:\Users\jon\bram\src-tauri\src\lib.rs"));
    assert!(is_lib_rs(r"src-tauri\src\lib.rs"));
    assert!(!is_lib_rs("src-tauri/src/libx.rs"));
    assert!(!is_lib_rs("lib.rs.bak"));
}

#[test]
fn grep_content_keeps_line_numbers_for_a_backslash_lib_rs_path() {
    let by = grep_content_by_file(r"src-tauri\src\lib.rs:120:fn x()", None);
    assert_eq!(by.len(), 1);
    assert_eq!(by[0].2.iter().map(|l| l.0).collect::<Vec<_>>(), vec![120]);
}

#[test]
fn a_read_stored_without_its_folder_gains_it_when_the_transcript_is_read_again() {
    let dir = ledger_dir("cwdfill");
    let path = dir.join("s1.jsonl");
    let lines = [
        r#"{"type":"user","timestamp":"2026-11-01T10:00:00.000Z","cwd":"/r/sub","message":{"role":"user","content":"hello"}}"#,
        r#"{"type":"assistant","timestamp":"2026-11-01T10:00:01.000Z","cwd":"/r/sub","message":{"id":"m1","model":"m","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"head -n 4 ../src-tauri/src/lib.rs"}}],"usage":{"input_tokens":1,"output_tokens":1}}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:02.000Z","cwd":"/r/sub","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"abc"}]}}"#,
    ];
    let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    append(&path, &lines);
    let src = Source::ClaudeMain {
        id: "s1".into(),
        path: path.clone(),
    };
    let db = dir.join("l.db");
    let mut ledger = Ledger::open(&db).unwrap();
    ledger.ingest_sources(&[src.clone()], None);
    // Back to a row stored without them.
    ledger
        .conn
        .execute("UPDATE reads SET cwd = NULL, shell_lines = NULL", [])
        .unwrap();
    ledger
        .conn
        .execute(
            "UPDATE sources SET read_to = 0, mtime_ms = -1, state = NULL, unreadable = 0, compactions = 0",
            [],
        )
        .unwrap();
    let st = ledger.ingest_sources(&[src], None);
    assert_eq!(st.calls_inserted, 0);
    assert_eq!(count(&ledger, "reads"), 1);
    let loaded = ledger.load(None);
    let r = &loaded[0].reads[0];
    assert_eq!(r.cwd.as_deref(), Some("/r/sub"));
    assert_eq!(r.shell_lines, Some(LineSpec::Head(4)));
    let _ = std::fs::remove_dir_all(&dir);
}

// token-accounting-files-one-row-per-file (region labels): a bodiless
// `mod name;` declares a file module elsewhere and encloses nothing, so it
// must not become a region's module; a module with a body still does.
#[test]
fn a_bodiless_mod_declaration_is_not_a_module() {
    let src = "mod search_index;\nfn serve() {\n    x();\n}\n#[cfg(test)]\nmod tests {\n    fn a() {}\n}\n";
    let (fns, mods) = code_items(src);
    let mod_names: Vec<&str> = mods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(mod_names, vec!["tests"]);
    assert!(fns.iter().any(|f| f.name == "serve"));
}

fn pace_fixture() -> Vec<RawCall> {
    vec![
        raw(0, "m", 1000, 800, 1),
        raw(10_000, "m", 1100, 900, 1),
        raw(20_000, "m", 1200, 1000, 1),
        raw(620_000, "m", 1300, 1100, 1),
    ]
}

#[test]
fn pace_counts_turns_by_the_gap_rule_and_pins_its_wire_shape() {
    let times: Vec<i64> = pace_fixture().iter().map(|c| c.at_ms).collect();
    let p = pace_of(&times).unwrap();
    assert_eq!(p.turns, 2);
    assert_eq!(p.active_ms, 20_000);
    assert_eq!(p.calls_per_turn, 2.0);
    assert_eq!(p.calls_per_active_hour, 720.0);
    assert!(pace_of(&[5]).is_none(), "one call has no pace");
    assert!(pace_of(&[]).is_none());

    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![session("p", Thread::Main, pace_fixture())],
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let v = serde_json::to_value(&report.sessions[0]).unwrap();
    let pace = v["pace"].as_object().unwrap();
    let mut keys: Vec<_> = pace.keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["activeMs", "callsPerActiveHour", "callsPerTurn", "turns"]
    );
    assert_eq!(v["pace"]["turns"], 2);
    assert_eq!(v["pace"]["activeMs"], 20_000);
}

#[test]
fn item_calls_count_main_thread_calls_credited_to_each_item_per_model() {
    let windows = vec![
        ClaimWindow {
            from_ms: 0,
            to_ms: 25_000,
            kind: "approved".into(),
            ids: vec!["a".into(), "b".into()],
        },
        ClaimWindow {
            from_ms: 600_000,
            to_ms: 700_000,
            kind: "approved".into(),
            ids: vec!["a".into()],
        },
    ];
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![session("p", Thread::Main, pace_fixture())],
            windows: Some(windows),
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let row = &report.constrained.by_model[0];
    assert_eq!(row.item_calls.items, 2);
    assert_eq!(row.item_calls.p50, 3);
    assert_eq!(row.item_calls.p90, 4);
    assert_eq!(row.item_calls.max, 4);
    let v = serde_json::to_value(&row.item_calls).unwrap();
    let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["items", "max", "p25", "p50", "p75", "p90"]);
}

fn reads_file(thread: Thread, session: &str, reads: Vec<ReadEvent>) -> Arc<ParsedFile> {
    Arc::new(ParsedFile {
        provider: "claude",
        session_id: session.into(),
        thread: Some(thread),
        reads,
        compactions: 0,
        ..Default::default()
    })
}

fn read_at(path: &str, bytes: u64, at_ms: i64, shell: bool, cwd: Option<&str>) -> ReadEvent {
    ReadEvent {
        path: path.into(),
        bytes,
        at_ms,
        via_shell: shell,
        cwd: cwd.map(String::from),
        ..Default::default()
    }
}

#[test]
fn session_reads_aggregates_orders_and_counts_elsewhere() {
    let mut main = reads_file(
        Thread::Main,
        "s1",
        vec![
            read_at("/proj/a.txt", 10, 100, false, None),
            read_at("/proj/a.txt", 5, 300, true, None),
            read_at("/proj/b.txt", 7, 200, false, None),
            read_at("/other/x.txt", 1, 50, false, None),
            read_at("../outside.txt", 1, 60, false, Some("/proj")),
        ],
    );
    Arc::get_mut(&mut main).unwrap().compactions = 2;
    let sub = reads_file(
        Thread::Subagent,
        "s1",
        vec![read_at("/proj/b.txt", 3, 400, false, None)],
    );
    let stranger = reads_file(
        Thread::Main,
        "s2",
        vec![read_at("/proj/z.txt", 9, 999, false, None)],
    );
    let r = session_reads_report(&[main, sub, stranger], "/proj", None, "claude:s1");
    assert_eq!(r.elsewhere, 2);
    assert_eq!(r.compactions, 2);
    let order: Vec<&str> = r.paths.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(order, ["b.txt", "a.txt"]);
    let b = &r.paths[0];
    assert_eq!((b.reads, b.main_reads, b.subagent_reads), (2, 1, 1));
    assert_eq!(b.bytes, 10);
    let a = &r.paths[1];
    assert_eq!((a.reads, a.via_shell_reads, a.last_at_ms), (2, 1, 300));
}

#[test]
fn session_reads_wire_shape() {
    let f = reads_file(
        Thread::Main,
        "s1",
        vec![read_at("/proj/a.txt", 10, 100, false, None)],
    );
    let r = session_reads_report(&[f], "/proj", None, "claude:s1");
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "session": "claude:s1",
            "paths": [{
                "path": "a.txt", "reads": 1, "bytes": 10, "mainReads": 1,
                "subagentReads": 0, "viaShellReads": 0, "lastAtMs": 100
            }],
            "elsewhere": 0,
            "compactions": 0
        })
    );
}

#[test]
fn session_reads_param_requires_provider_and_id() {
    assert_eq!(
        session_reads_param("session=claude%3Aabc"),
        Some(("claude".into(), "abc".into()))
    );
    assert_eq!(
        session_reads_param("session=claude:abc"),
        Some(("claude".into(), "abc".into()))
    );
    assert_eq!(session_reads_param("session=abc"), None);
    assert_eq!(session_reads_param("session=claude:"), None);
    assert_eq!(session_reads_param(""), None);
}

const CL_BOUNDARY: &str = r#"{"type":"system","subtype":"compact_boundary","timestamp":"2026-11-09T15:00:06.000Z","compactMetadata":{"trigger":"auto","preTokens":999}}"#;

#[test]
fn claude_boundary_records_the_last_calls_context_and_model() {
    let text = [
        assistant("m1", "2026-11-09T15:00:01.000Z", 10, 200, 30, 5),
        assistant("m2", "2026-11-09T15:00:03.000Z", 20, 700, 80, 5),
        CL_BOUNDARY.to_string(),
    ]
    .join("\n");
    let pf = parse_claude_text(&text, "s", Thread::Main, None);
    assert_eq!(pf.compactions, 1);
    assert_eq!(
        pf.compaction_points,
        vec![CompactionPoint {
            at_ms: t("2026-11-09T15:00:06.000Z"),
            before: 800,
            model: "claude-opus-5-5".into(),
        }]
    );
}

#[test]
fn claude_boundary_with_no_prior_call_records_no_point() {
    let pf = parse_claude_text(CL_BOUNDARY, "s", Thread::Main, None);
    assert_eq!(pf.compactions, 1);
    assert!(pf.compaction_points.is_empty());
}

#[test]
fn codex_compacted_records_the_token_count_context_and_the_window() {
    let count = codex_count("2026-11-09T15:00:05.000Z", 2, 1000, 900, 800, 100).replace(
        r#""last_token_usage""#,
        r#""model_context_window":258400,"last_token_usage""#,
    );
    let text = [
        CX_META.to_string(),
        CX_CTX.to_string(),
        count,
        CX_COMPACT.to_string(),
    ]
    .join("\n");
    let pf = parse_codex_text(&text, "fb");
    assert_eq!(pf.compactions, 1);
    assert_eq!(pf.context_window, Some(258_400));
    assert_eq!(
        pf.compaction_points,
        vec![CompactionPoint {
            at_ms: t("2026-11-09T15:00:06.000Z"),
            before: pf.calls[0].context,
            model: "gpt-5.5".into(),
        }]
    );
    assert_eq!(pf.calls[0].context, 900);
}

#[test]
fn compaction_points_wire_shape_and_median() {
    let pts = [
        ("claude", "m-a", 300, None),
        ("claude", "m-a", 100, None),
        ("claude", "m-b", 200, None),
        ("claude", "m-a", 400, None),
        ("codex", "g", 230, Some(258_400)),
    ];
    let got = aggregate_compaction_points(&pts);
    let v = serde_json::to_value(&got).unwrap();
    let keys = |x: &serde_json::Value| -> Vec<String> {
        let mut k: Vec<String> = x.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(&v), vec!["providers"]);
    let claude = &v["providers"]["claude"];
    assert_eq!(
        keys(claude),
        vec!["byModel", "count", "max", "median", "min"]
    );
    assert_eq!(claude["count"], 4);
    assert_eq!(claude["min"], 100);
    assert_eq!(claude["max"], 400);
    // Even count: the lower-middle value.
    assert_eq!(claude["median"], 200);
    assert_eq!(keys(&claude["byModel"]), vec!["m-a", "m-b"]);
    assert_eq!(claude["byModel"]["m-a"]["median"], 300);
    let codex = &v["providers"]["codex"];
    assert_eq!(
        keys(codex),
        vec!["byModel", "count", "max", "median", "min", "window"]
    );
    assert_eq!(codex["window"], 258_400);
    assert!(aggregate_compaction_points(&[]).providers.is_empty());
}

// --- resolve_suggest ---------------------------------------------------------

fn suggest_points() -> CompactionPoints {
    aggregate_compaction_points(&[
        ("claude", "claude-fable-5-1", 968_226, None),
        ("codex", "gpt-5.5", 253_000, Some(258_400)),
    ])
}

fn shipped() -> BTreeMap<String, u64> {
    effective_compaction_fallback(None)
}

#[test]
fn suggest_window_beats_ceiling_beats_default_beats_none() {
    let pts = suggest_points();
    let fb = shipped();
    // No recorded window (Claude): the model's measured ceiling.
    let r = resolve_suggest(
        None,
        None,
        "claude",
        "claude-fable-5-1",
        Some(&pts),
        None,
        &fb,
    );
    assert_eq!(r.tokens, 387_290);
    assert_eq!(r.basis.kind, SuggestBasisKind::Ceiling);
    assert_eq!(r.basis.point, 968_226);
    assert_eq!(r.basis.share, 40);
    assert_eq!(r.basis.source, "claude-fable-5-1");

    // A recorded window wins over a measured ceiling: the ceiling is a lower
    // bound (few compactions seen), the window an upper one.
    let r = resolve_suggest(
        None,
        None,
        "claude",
        "claude-fable-5-1",
        Some(&pts),
        Some(SessionBasis::Window(1_000_000)),
        &fb,
    );
    assert_eq!(r.tokens, 400_000);
    assert_eq!(r.basis.kind, SuggestBasisKind::Window);
    assert_eq!(r.basis.source, "claude");

    // The point the session's statusLine implies beats all of them: it is
    // this Claude's own auto-compact window (395k on the default for 1M
    // models), so the offer comes at 40% of where it will compact, not at
    // the compaction (limits-review-fixes-on-524).
    let r = resolve_suggest(
        None,
        None,
        "claude",
        "claude-fable-5-1",
        Some(&pts),
        Some(SessionBasis::Reported(395_210)),
        &fb,
    );
    assert_eq!(r.tokens, 158_084);
    assert_eq!(r.basis.kind, SuggestBasisKind::Reported);
    assert_eq!(r.basis.point, 395_210);
    assert_eq!(r.basis.source, "claude");

    // A model with no compaction of its own also takes the window.
    let r = resolve_suggest(
        None,
        None,
        "codex",
        "gpt-6",
        Some(&pts),
        Some(SessionBasis::Window(258_400)),
        &fb,
    );
    assert_eq!(r.tokens, 103_360);
    assert_eq!(r.basis.kind, SuggestBasisKind::Window);
    assert_eq!(r.basis.source, "codex");

    // No window: the provider default.
    let r = resolve_suggest(None, None, "claude", "other", Some(&pts), None, &fb);
    assert_eq!(r.tokens, 386_800);
    assert_eq!(r.basis.kind, SuggestBasisKind::Default);

    // No cache at all still resolves a default.
    let r = resolve_suggest(None, None, "codex", "m", None, None, &fb);
    assert_eq!(
        (r.tokens, r.basis.kind),
        (101_200, SuggestBasisKind::Default)
    );

    // compaction-fallbacks-antigravity-opencode: the providers that never
    // compact still resolve a shipped default.
    let r = resolve_suggest(None, None, "opencode", "m", Some(&pts), None, &fb);
    assert_eq!(
        (r.tokens, r.basis.kind),
        (400_000, SuggestBasisKind::Default)
    );
    let r = resolve_suggest(None, None, "antigravity", "m", None, None, &fb);
    assert_eq!(
        (r.tokens, r.basis.kind),
        (400_000, SuggestBasisKind::Default)
    );

    // Nothing: a provider the fallback map doesn't know gets no suggestion.
    let r = resolve_suggest(None, None, "cursor", "m", Some(&pts), None, &fb);
    assert_eq!((r.tokens, r.basis.kind), (0, SuggestBasisKind::None));
    assert_eq!(r.basis.share, 40);
}

#[test]
fn suggest_legacy_absolute_only_without_a_share() {
    let fb = shipped();
    let r = resolve_suggest(None, Some(400_000), "claude", "m", None, None, &fb);
    assert_eq!(
        (r.tokens, r.basis.kind),
        (400_000, SuggestBasisKind::Absolute)
    );
    assert_eq!((r.basis.point, r.basis.share), (400_000, 0));

    let r = resolve_suggest(Some(25), Some(400_000), "claude", "m", None, None, &fb);
    assert_eq!(
        (r.tokens, r.basis.kind),
        (241_750, SuggestBasisKind::Default)
    );

    let r = resolve_suggest(None, Some(0), "claude", "m", None, None, &fb);
    assert_eq!((r.tokens, r.basis.kind), (0, SuggestBasisKind::None));
}

#[test]
fn suggest_share_zero_is_off_and_rounds() {
    let fb = shipped();
    let r = resolve_suggest(Some(0), None, "claude", "m", None, None, &fb);
    assert_eq!((r.tokens, r.basis.kind), (0, SuggestBasisKind::None));
    // 33% of 967,000 = 319,110 exactly; 33% of 1,001 = 330.33 -> 330.
    let mut custom = BTreeMap::new();
    custom.insert("claude".to_string(), 1_001u64);
    let r = resolve_suggest(Some(33), None, "claude", "m", None, None, &custom);
    assert_eq!(r.tokens, 330);
    custom.insert("claude".to_string(), 1_005);
    let r = resolve_suggest(Some(50), None, "claude", "m", None, None, &custom);
    assert_eq!(r.tokens, 503, "502.5 rounds up");
}

#[test]
fn suggest_config_overrides_win_over_shipped() {
    let mut o = BTreeMap::new();
    o.insert("codex".to_string(), 200_000u64);
    o.insert("opencode".to_string(), 100_000u64);
    let m = effective_compaction_fallback(Some(&o));
    assert_eq!(m["claude"], 967_000);
    assert_eq!(m["codex"], 200_000);
    assert_eq!(m["opencode"], 100_000);
}

#[test]
fn suggest_resolved_view_wire_shape() {
    let pts = suggest_points();
    let v = suggest_resolved_view(None, None, Some(&pts), &shipped());
    assert_eq!(v["share"], 40);
    let claude = &v["providers"]["claude"];
    let mut keys: Vec<_> = claude.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["byModel", "kind", "point", "tokens"]);
    assert_eq!(claude["tokens"], 386_800);
    assert_eq!(
        claude["byModel"]["claude-fable-5-1"],
        serde_json::json!({ "tokens": 387_290, "kind": "ceiling", "point": 968_226 })
    );
    let codex = &v["providers"]["codex"];
    let mut keys: Vec<_> = codex.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["byModel", "kind", "point", "tokens", "window"]);
    assert_eq!(codex["window"], 258_400);
    assert_eq!(codex["tokens"], 103_360);
    assert_eq!(codex["kind"], "window");
}

// --- handoff-recovery-instrument ------------------------------------------

#[test]
fn shell_write_targets_find_redirects_sed_tee_and_moves_and_skip_devices() {
    let w = |c: &str| shell_write_targets(c);
    assert_eq!(w("echo x > /tmp/out.json"), ["/tmp/out.json"]);
    assert_eq!(w("cat a.txt >> notes.md 2>&1"), ["notes.md"]);
    assert_eq!(w("sed -i '' 's/a/b/' /r/d.toml"), ["/r/d.toml"]);
    assert_eq!(w("sed -i -e 's/a/b/' x.rs y.rs"), ["x.rs", "y.rs"]);
    assert_eq!(w("jq . in.json | tee -a /tmp/log.txt"), ["/tmp/log.txt"]);
    assert_eq!(w("cp src/a.rs /tmp/backup/a.rs"), ["/tmp/backup/a.rs"]);
    assert_eq!(w("rm -f docs/old.md"), ["docs/old.md"]);
    assert!(w("cargo test 2>&1 | head").is_empty());
    assert!(w("grep -n 'x -> y' lib.rs > /dev/null").is_empty());
    assert!(
        w("echo \"$OUT\" > $FILE").is_empty(),
        "shell expansion is not a file"
    );
    assert!(w("sed -n '1,5p' a.rs").is_empty(), "sed without -i reads");
    assert!(
        w("grep -n 'if n > 0' lib.rs").is_empty(),
        "a quoted > is not a redirect"
    );
    assert!(w("jq '.[] | select(.n > 5000)' x.json").is_empty());
    assert!(w("awk '$1 > 200' f.txt | head").is_empty());
    assert!(
        w("echo x > deadline").is_empty(),
        "no slash or extension: not taken for a file"
    );
    assert_eq!(w("printf '%s' \"a > b\" > out.txt"), ["out.txt"]);
}

#[test]
fn shell_search_kind_tells_history_from_tree_from_a_file_grep() {
    let k = |c: &str| shell_search_kind(c);
    assert_eq!(
        k("curl -4 -sS \"http://127.0.0.1:1/__search?q=x&limit=5\""),
        Some("history".into())
    );
    assert_eq!(k("rg -n 'foo' src"), Some("tree".into()));
    assert_eq!(k("rg foo"), Some("tree".into()));
    assert_eq!(k("grep -rn foo ."), Some("tree".into()));
    assert_eq!(k("git grep -n foo"), Some("tree".into()));
    assert_eq!(k("rg -n foo src/lib.rs"), None, "a named file is a read");
    assert_eq!(k("grep -n foo a.rs b.rs"), None);
    assert_eq!(k("cat x.md"), None);
}

#[test]
fn patch_paths_read_raw_and_exec_quoted_patches() {
    let raw = "*** Begin Patch\n*** Update File: /r/x.rs\n@@\n-a\n+b\n*** Add File: /r/new.md\n+hi\n*** End Patch";
    assert_eq!(patch_paths(raw), ["/r/x.rs", "/r/new.md"]);
    let quoted = r#"text(await tools.apply_patch("*** Begin Patch\n*** Delete File: docs/old.md\n*** End Patch"));"#;
    assert_eq!(patch_paths(quoted), ["docs/old.md"]);
    assert!(patch_paths("no patch here").is_empty());
}

#[test]
fn claude_edits_shell_writes_searches_and_turns_are_recorded_and_errors_are_not_writes() {
    // One record per line: the parser reads a transcript line by line, so the
    // two long records are concatenated from pieces.
    let assistant_line = [
            r#"{"type":"assistant","timestamp":"2026-11-01T10:00:01.000Z","message":{"id":"m1","model":"claude-opus-5-5","content":["#,
            r#"{"type":"tool_use","id":"tu1","name":"Edit","input":{"file_path":"/r/a.rs","old_string":"a","new_string":"b"}},"#,
            r#"{"type":"tool_use","id":"tu2","name":"Write","input":{"file_path":"/r/b.md","content":"x"}},"#,
            r#"{"type":"tool_use","id":"tu3","name":"Edit","input":{"file_path":"/r/c.rs","old_string":"q","new_string":"r"}},"#,
            r#"{"type":"tool_use","id":"tu4","name":"Bash","input":{"command":"echo x > /tmp/out.json && sed -i '' 's/a/b/' /r/d.toml"}},"#,
            r#"{"type":"tool_use","id":"tu5","name":"Grep","input":{"pattern":"foo","output_mode":"content"}},"#,
            r#"{"type":"tool_use","id":"tu6","name":"Bash","input":{"command":"curl -4 -sS \"http://127.0.0.1:1/__search?q=x\""}},"#,
            r#"{"type":"tool_use","id":"tu7","name":"Bash","input":{"command":"rg -n foo src | head"}},"#,
            r#"{"type":"tool_use","id":"tu8","name":"NotebookEdit","input":{"notebook_path":"/r/nb.ipynb","new_source":"x"}},"#,
            r#"{"type":"tool_use","id":"tu9","name":"Grep","input":{"pattern":"bar","path":"/r/src/lib.rs","output_mode":"content"}}"#,
            r#"],"usage":{"input_tokens":1,"output_tokens":1}}}"#,
        ]
        .concat();
    let results_line = [
            r#"{"type":"user","timestamp":"2026-11-01T10:00:02.000Z","message":{"role":"user","content":["#,
            r#"{"type":"tool_result","tool_use_id":"tu1","content":"The file /r/a.rs has been updated successfully."},"#,
            r#"{"type":"tool_result","tool_use_id":"tu2","content":"File created successfully at: /r/b.md"},"#,
            r#"{"type":"tool_result","tool_use_id":"tu3","is_error":true,"content":"String to replace not found in file."},"#,
            r#"{"type":"tool_result","tool_use_id":"tu4","content":""},"#,
            r#"{"type":"tool_result","tool_use_id":"tu5","content":"/r/a.rs:1:foo"},"#,
            r#"{"type":"tool_result","tool_use_id":"tu6","content":"[]"},"#,
            r#"{"type":"tool_result","tool_use_id":"tu7","content":"src/x.rs:1:foo"},"#,
            r#"{"type":"tool_result","tool_use_id":"tu8","content":"ok"},"#,
            r#"{"type":"tool_result","tool_use_id":"tu9","content":"12:bar"}"#,
            r#"]}}"#,
        ]
        .concat();
    let lines = [
        r#"{"type":"user","timestamp":"2026-11-01T10:00:00.000Z","cwd":"/r","message":{"role":"user","content":"hello"}}"#,
        assistant_line.as_str(),
        results_line.as_str(),
        r#"{"type":"user","timestamp":"2026-11-01T10:00:03.000Z","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued from a previous conversation."}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:04.000Z","message":{"role":"user","content":"[Request interrupted by user]"}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:05.000Z","message":{"role":"user","content":[{"type":"text","text":"<task-notification>done</task-notification>"}]}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:06.000Z","isMeta":true,"message":{"role":"user","content":"injected"}}"#,
        r#"{"type":"user","timestamp":"2026-11-01T10:00:07.000Z","message":{"role":"user","content":[{"type":"text","text":"two"}]}}"#,
    ]
    .join("\n");
    let pf = parse_claude_text(&lines, "s", Thread::Main, None);
    let writes: Vec<(&str, &str)> = pf
        .writes
        .iter()
        .map(|w| (w.key.as_str(), w.path.as_str()))
        .collect();
    assert_eq!(
        writes,
        [
            ("tu1#w0", "/r/a.rs"),
            ("tu2#w0", "/r/b.md"),
            ("tu4#w0", "/r/d.toml"),
            ("tu4#w1", "/tmp/out.json"),
            ("tu8#w0", "/r/nb.ipynb"),
        ],
        "the failed Edit (tu3) wrote nothing"
    );
    assert_eq!(pf.writes[0].cwd.as_deref(), Some("/r"));
    let searches: Vec<(&str, &str)> = pf
        .searches
        .iter()
        .map(|s| (s.key.as_str(), s.kind.as_str()))
        .collect();
    assert_eq!(
        searches,
        [("tu5#s", "grep"), ("tu6#s", "history"), ("tu7#s", "tree")],
        "a Grep of one file (tu9) is a read, not a search"
    );
    // The pathless Grep and the shell commands still credit their reads.
    assert!(pf
        .reads
        .iter()
        .any(|r| r.path == "/r/a.rs" && r.key == "tu5#0"));
    assert!(pf.reads.iter().any(|r| r.path == "/r/src/lib.rs"));
    let turns: Vec<i64> = pf.turns.iter().map(|t| t.at_ms).collect();
    assert_eq!(
        turns,
        [t("2026-11-01T10:00:00.000Z"), t("2026-11-01T10:00:07.000Z")],
        "the compaction summary, the interruption, the task notification and the meta record are not turns"
    );
}

#[test]
fn codex_patches_quoted_in_exec_and_as_their_own_tool_are_writes_and_task_starts_are_turns() {
    let lines = [
        CX_META.to_string(),
        CX_CTX.to_string(),
        r#"{"type":"event_msg","timestamp":"2026-11-09T15:00:00.000Z","payload":{"type":"task_started"}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:01.000Z","payload":{"type":"custom_tool_call","name":"exec","call_id":"c1","input":"text(await tools.exec_command({cmd:\"sed -n '1,3p' src/x.rs\"}));\ntext(await tools.apply_patch(\"*** Begin Patch\\n*** Update File: /r/src/x.rs\\n@@\\n-a\\n+b\\n*** End Patch\"));"}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:02.000Z","payload":{"type":"custom_tool_call_output","call_id":"c1","output":"line\nSuccess."}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:03.000Z","payload":{"type":"function_call","name":"apply_patch","call_id":"c2","arguments":"{\"input\":\"*** Begin Patch\\n*** Add File: /r/new.md\\n+hi\\n*** End Patch\"}"}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:04.000Z","payload":{"type":"function_call_output","call_id":"c2","output":"Success."}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:05.000Z","payload":{"type":"custom_tool_call","name":"exec","call_id":"c3","input":"text(await tools.exec_command({cmd:\"curl -4 -sS 'http://127.0.0.1:1/__search?q=x'\"}));"}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:06.000Z","payload":{"type":"custom_tool_call_output","call_id":"c3","output":"[]"}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:07.000Z","payload":{"type":"custom_tool_call","name":"exec","call_id":"c4","input":"text(await tools.apply_patch(\"*** Begin Patch\\n*** Update File: /r/unchanged.rs\\n*** End Patch\"));"}}"#.to_string(),
        r#"{"type":"response_item","timestamp":"2026-11-09T15:00:08.000Z","payload":{"type":"custom_tool_call_output","call_id":"c4","output":"Script failed\nWall time 0.1 seconds\nOutput:\n\nScript error:\napply_patch verification failed: Failed to find expected lines in /r/unchanged.rs"}}"#.to_string(),
        r#"{"type":"event_msg","timestamp":"2026-11-09T15:00:10.000Z","payload":{"type":"task_started"}}"#.to_string(),
    ]
    .join("\n");
    let pf = parse_codex_text(&lines, "fallback");
    let writes: Vec<(&str, &str)> = pf
        .writes
        .iter()
        .map(|w| (w.key.as_str(), w.path.as_str()))
        .collect();
    assert_eq!(writes, [("c1#w0", "/r/src/x.rs"), ("c2#w0", "/r/new.md")]);
    assert!(
        pf.reads.iter().any(|r| r.path == "src/x.rs" && r.via_shell),
        "the exec's read still counts"
    );
    let searches: Vec<&str> = pf.searches.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(searches, ["history"]);
    assert_eq!(pf.turns.len(), 2);
    assert_eq!(pf.turns[0].key, "t2");
}

fn write_snapshot(root: &Path, ms: i64, json: &str) {
    let dir = root.join(".bram").join("worklist-history");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{ms}.json")), json).unwrap();
}

#[test]
fn handoff_blocks_sort_reads_find_the_first_edit_on_any_thread_and_tell_fresh_from_continued_and_resumed(
) {
    let dir = ledger_dir("handoff");
    let root = dir.to_string_lossy().into_owned();
    write_snapshot(&dir, 50, r#"{"items":[{"id":"a","files":["src/a.rs"]}]}"#);
    // b is declared only in a snapshot after its start: the scan goes forward.
    write_snapshot(
        &dir,
        5000,
        r#"{"items":[{"id":"a","files":["src/a.rs"]},{"id":"b","files":["docs/"]}]}"#,
    );
    let abs = |p: &str| format!("{root}/{p}");
    let read = |at: i64, path: &str, bytes: u64| ReadEvent {
        key: format!("r{at}"),
        path: path.to_string(),
        bytes,
        at_ms: at,
        ..Default::default()
    };
    let write = |at: i64, path: &str| WriteEvent {
        key: format!("w{at}"),
        path: path.to_string(),
        at_ms: at,
        cwd: None,
    };
    let s1_main = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s1".into(),
        thread: Some(Thread::Main),
        calls: vec![
            raw(100, "m", 1000, 800, 1),
            raw(110, "m", 1100, 800, 1),
            raw(150, "m", 1200, 800, 1),
            raw(200, "m", 1300, 800, 1),
            raw(300, "m", 1400, 800, 1),
            raw(350, "m", 1500, 800, 1),
        ],
        reads: vec![
            read(102, &abs("src/a.rs"), 10),
            read(120, ".bram/worklist-drafts/a.md", 20),
            read(130, "/Users/x/.claude/projects/foo.jsonl", 30),
            read(140, &abs("src/other.rs"), 40),
            read(170, &abs("src/late.rs"), 50),
            read(310, &abs("docs/readme.md"), 60),
        ],
        writes: vec![
            write(125, ".bram/worklist.json"),
            write(160, &abs("src/a.rs")),
        ],
        searches: vec![SearchEvent {
            key: "s135".into(),
            kind: "history".into(),
            at_ms: 135,
        }],
        turns: vec![
            TurnEvent {
                key: "t100".into(),
                at_ms: 100,
            },
            TurnEvent {
                key: "t145".into(),
                at_ms: 145,
            },
            TurnEvent {
                key: "t180".into(),
                at_ms: 180,
            },
        ],
        ..Default::default()
    });
    let s1_sub = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s1".into(),
        thread: Some(Thread::Subagent),
        agent_id: Some("ag1".into()),
        calls: vec![raw(315, "m", 500, 0, 1)],
        writes: vec![write(320, &abs("docs/x.md"))],
        ..Default::default()
    });
    let s2_main = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s2".into(),
        thread: Some(Thread::Main),
        calls: vec![raw(500, "m", 900, 0, 1), raw(520, "m", 950, 0, 1)],
        ..Default::default()
    });
    let win = |from: i64, to: i64, id: &str| ClaimWindow {
        from_ms: from,
        to_ms: to,
        kind: "approved".into(),
        ids: vec![id.into()],
    };
    let report = build_report(
        ReportInput {
            root: &root,
            files: vec![s1_main, s1_sub, s2_main],
            windows: Some(vec![
                win(105, 250, "a"),
                win(290, 400, "b"),
                win(490, 600, "a"),
            ]),
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let s1 = report
        .sessions
        .iter()
        .find(|s| s.id == "s1" && s.thread == Thread::Main)
        .unwrap();
    let a = s1.items.iter().find(|i| i.id == "a").unwrap();
    let h = a.handoff.as_ref().expect("main-thread item has a handoff");
    assert_eq!(h.start, "fresh");
    assert!(h.fresh);
    assert_eq!(h.prior_items, 0);
    assert_eq!(h.start_ms, 110);
    assert_eq!(h.context_at_start, 1100);
    assert_eq!(
        h.window_from_ms, 100,
        "a fresh start counts from the session's first call"
    );
    assert_eq!(h.pre_start_calls, 1);
    assert_eq!(h.declared_files, ["src/a.rs"]);
    assert_eq!(h.declared_source, Some(50));
    assert_eq!(
        h.first_edit_ms,
        Some(160),
        "the worklist write at 125 is not an edit"
    );
    assert_eq!(h.first_edit_path.as_deref(), Some("src/a.rs"));
    assert!(!h.no_edit);
    assert!(!h.compacted_before);
    let e = &h.to_first_edit;
    assert_eq!(e.calls, 3);
    assert_eq!(
        e.user_turns, 1,
        "the turn at the window's start is not handed back; the one at 180 is after the edit"
    );
    assert_eq!(e.declared_reads, ReadPile { n: 1, bytes: 10 });
    assert_eq!(e.carrier_reads, ReadPile { n: 1, bytes: 20 });
    assert_eq!(e.other_reads.n, 2);
    assert_eq!(e.other_reads.bytes, 70);
    assert_eq!(
        e.other_reads.paths,
        ["/Users/x/.claude/projects/foo.jsonl", "src/other.rs"],
        "a read outside the root keeps its raw path"
    );
    assert_eq!(e.searches, 1);
    assert_eq!(e.search_kinds.get("history"), Some(&1));
    let f = h
        .from_start
        .as_ref()
        .expect("a fresh start also counts from its Start");
    assert_eq!(f.calls, 2, "110 and 150");
    assert_eq!(f.user_turns, 1);
    assert_eq!(
        f.declared_reads,
        ReadPile::default(),
        "the read at 102 came before Start"
    );
    assert_eq!(f.carrier_reads, ReadPile { n: 1, bytes: 20 });
    assert_eq!(f.other_reads.n, 2);

    let b = s1.items.iter().find(|i| i.id == "b").unwrap();
    let h = b.handoff.as_ref().unwrap();
    assert_eq!(h.start, "continued");
    assert!(!h.fresh);
    assert_eq!(h.prior_items, 1);
    assert_eq!(h.window_from_ms, 300);
    assert_eq!(h.pre_start_calls, 0);
    assert_eq!(h.declared_files, ["docs"]);
    assert_eq!(h.declared_source, Some(5000));
    assert!(
        h.from_start.is_none(),
        "a continued start's window is its Start"
    );
    assert_eq!(
        h.first_edit_ms,
        Some(320),
        "the subagent's write is the first edit"
    );
    assert_eq!(h.first_edit_path.as_deref(), Some("docs/x.md"));
    assert_eq!(h.to_first_edit.calls, 1);
    assert_eq!(
        h.to_first_edit.declared_reads,
        ReadPile { n: 1, bytes: 60 },
        "a directory entry covers the files under it"
    );

    let s2 = report
        .sessions
        .iter()
        .find(|s| s.id == "s2" && s.thread == Thread::Main)
        .unwrap();
    let h = s2.items[0].handoff.as_ref().unwrap();
    assert_eq!(h.start, "resumed", "an earlier session credited the item");
    assert!(h.fresh);
    assert!(h.no_edit);
    assert_eq!(h.first_edit_ms, None);
    assert_eq!(
        h.to_first_edit.calls, 2,
        "no edit: the window runs to the item's last credited call"
    );
    assert_eq!(
        h.declared_source,
        Some(50),
        "the newest snapshot at or before the start"
    );
    assert_eq!(h.context_at_start, 900);

    let sub = report
        .sessions
        .iter()
        .find(|s| s.thread == Thread::Subagent)
        .unwrap();
    assert!(sub.items.iter().all(|i| i.handoff.is_none()));
    let v = serde_json::to_value(a).unwrap();
    let mut keys: Vec<&str> = v["handoff"]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "compactedBefore",
            "contextAtStart",
            "declaredFiles",
            "declaredSource",
            "firstEditMs",
            "firstEditPath",
            "fresh",
            "fromStart",
            "noEdit",
            "preStartCalls",
            "priorItems",
            "start",
            "startMs",
            "toFirstEdit",
            "windowFromMs"
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn handoff_start_is_the_first_call_inside_an_approved_window() {
    let dir = ledger_dir("handoff-start");
    let root = dir.to_string_lossy().into_owned();
    let main = |id: &str, calls: Vec<RawCall>| {
        Arc::new(ParsedFile {
            provider: "claude",
            session_id: id.into(),
            thread: Some(Thread::Main),
            calls,
            ..Default::default()
        })
    };
    let win_kind = |from: i64, to: i64, kind: &str, id: &str| ClaimWindow {
        from_ms: from,
        to_ms: to,
        kind: kind.into(),
        ids: vec![id.into()],
    };
    let report = build_report(
        ReportInput {
            root: &root,
            files: vec![
                // a: feedback only for x; an empty approved window for y.
                main(
                    "a",
                    vec![raw(100, "m", 1000, 0, 1), raw(110, "m", 1000, 0, 1)],
                ),
                // b: approved start of x and y; z starts.
                main(
                    "b",
                    vec![raw(500, "m", 1000, 0, 1), raw(520, "m", 1000, 0, 1)],
                ),
                // c: z resumed.
                main("c", vec![raw(900, "m", 1000, 0, 1)]),
                main("e", vec![raw(700, "m", 1000, 0, 1)]),
                main("d", vec![raw(300, "m", 1000, 0, 1)]),
            ],
            windows: Some(vec![
                win_kind(90, 120, "iterate", "x"),
                win_kind(200, 250, "approved", "y"),
                win_kind(290, 310, "approved", "z"),
                win_kind(490, 530, "approved", "x"),
                win_kind(690, 730, "approved", "y"),
                win_kind(890, 950, "approved", "z"),
            ]),
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let sess = |id: &str| {
        report
            .sessions
            .iter()
            .find(|s| s.id == id && s.thread == Thread::Main)
            .unwrap()
    };
    let handoff = |sid: &str, item: &str| {
        sess(sid)
            .items
            .iter()
            .find(|i| i.id == item)
            .and_then(|i| i.handoff.as_ref())
    };
    assert!(
        handoff("a", "x").is_none(),
        "feedback does not start an item"
    );
    assert!(
        handoff("a", "y").is_none(),
        "an approved window with no call"
    );
    assert_eq!(handoff("b", "x").unwrap().start, "fresh");
    assert_eq!(handoff("e", "y").unwrap().start, "fresh");
    assert_eq!(handoff("b", "x").unwrap().start_ms, 500);
    assert_eq!(handoff("d", "z").unwrap().start, "fresh");
    assert_eq!(handoff("c", "z").unwrap().start, "resumed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_compaction_before_the_start_is_flagged() {
    let main = session(
        "s1",
        Thread::Main,
        vec![
            raw(100, "m", 400_000, 0, 1),
            raw(110, "m", 120_000, 0, 1),
            raw(150, "m", 130_000, 0, 1),
        ],
    );
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![main],
            windows: Some(vec![ClaimWindow {
                from_ms: 140,
                to_ms: 200,
                kind: "approved".into(),
                ids: vec!["a".into()],
            }]),
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let h = report.sessions[0].items[0].handoff.as_ref().unwrap();
    assert!(h.compacted_before);
    assert_eq!(h.start, "fresh");
}

#[test]
fn a_v4_ledger_is_reread_once_for_writes_and_turns_and_a_second_pass_stores_nothing_twice() {
    let dir = ledger_dir("v5");
    let src = claude_source(&dir);
    append(
        src.path(),
        &[
            r#"{"type":"user","timestamp":"2026-11-01T10:00:00.000Z","message":{"role":"user","content":"go"}}"#.to_string(),
            r#"{"type":"assistant","timestamp":"2026-11-01T10:00:01.000Z","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"tool_use","id":"tu1","name":"Edit","input":{"file_path":"/r/a.rs"}},{"type":"tool_use","id":"tu2","name":"Bash","input":{"command":"rg foo"}}],"usage":{"input_tokens":1,"cache_read_input_tokens":10,"output_tokens":5}}}"#.to_string(),
            tool_result("2026-11-01T10:00:02.000Z", "tu1", "The file /r/a.rs has been updated successfully."),
            tool_result("2026-11-01T10:00:03.000Z", "tu2", "x.rs:1:foo"),
        ],
    );
    let db = dir.join("l.db");
    {
        let mut ledger = Ledger::open(&db).unwrap();
        let st = ledger.ingest_sources(&[src.clone()], None);
        assert_eq!(st.events_inserted, 3, "one write, one search, one turn");
        // Back to what v4 left: the rows, but no events.
        ledger
            .conn
            .execute_batch("DELETE FROM writes; DELETE FROM searches; DELETE FROM turns;")
            .unwrap();
        ledger.conn.pragma_update(None, "user_version", 4).unwrap();
    }
    let mut ledger = Ledger::open(&db).unwrap();
    let read_to: i64 = ledger
        .conn
        .query_row("SELECT read_to FROM sources", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        read_to, 0,
        "the migration asks for a re-read from the start"
    );
    let st = ledger.ingest_sources(&[src.clone()], None);
    assert_eq!(st.calls_inserted, 0, "the calls were already stored");
    assert_eq!(st.events_inserted, 3);
    assert_eq!(count(&ledger, "writes"), 1);
    assert_eq!(count(&ledger, "searches"), 1);
    assert_eq!(count(&ledger, "turns"), 1);
    let st = ledger.ingest_sources(&[src.clone()], None);
    assert_eq!(st.unchanged, 1);
    assert_eq!(st.events_inserted, 0);
    // What comes back from the ledger is what the parser saw.
    let text = std::fs::read_to_string(src.path()).unwrap();
    let direct = parse_claude_text(&text, "sess1", Thread::Main, None);
    let loaded = ledger.load(None);
    assert_eq!(loaded[0].writes, direct.writes);
    assert_eq!(loaded[0].searches, direct.searches);
    assert_eq!(loaded[0].turns, direct.turns);
    assert_eq!(loaded[0].writes[0].key, "tu1#w0");
    let _ = std::fs::remove_dir_all(&dir);
}

// session-orientation-instrument: the per-session block, from claim windows.
fn orientation_report(
    windows: Option<Vec<ClaimWindow>>,
    edit_in_sub: bool,
) -> (Report, Orientation) {
    let write = |at: i64| WriteEvent {
        key: format!("w{at}"),
        path: "/r/src/a.rs".into(),
        at_ms: at,
        cwd: None,
    };
    let read = |at: i64, path: &str| ReadEvent {
        key: format!("r{at}"),
        path: path.into(),
        bytes: 10,
        at_ms: at,
        ..Default::default()
    };
    let turn = |at: i64| TurnEvent {
        key: format!("t{at}"),
        at_ms: at,
    };
    let main = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Main),
        calls: vec![
            raw(100, "m", 1000, 0, 1),
            raw(150, "m", 1100, 0, 1),
            raw(300, "m", 1200, 0, 1),
        ],
        reads: vec![
            read(110, "/r/src/b.rs"),
            read(120, "/r/.bram/worklist.json"),
            read(130, "/Users/x/.claude/foo.jsonl"),
        ],
        writes: if edit_in_sub {
            vec![]
        } else {
            vec![write(250)]
        },
        searches: vec![SearchEvent {
            key: "s1".into(),
            kind: "grep".into(),
            at_ms: 140,
        }],
        turns: vec![turn(100), turn(120), turn(180), turn(220), turn(280)],
        ..Default::default()
    });
    let sub = Arc::new(ParsedFile {
        provider: "claude",
        session_id: "s".into(),
        thread: Some(Thread::Subagent),
        agent_id: Some("ag".into()),
        calls: vec![raw(200, "m", 500, 0, 1)],
        writes: if edit_in_sub {
            vec![write(250)]
        } else {
            vec![]
        },
        ..Default::default()
    });
    let report = build_report(
        ReportInput {
            root: "/r",
            files: vec![main, sub],
            windows,
            ..Default::default()
        },
        &mut NoSpans,
        None,
    );
    let main_row = report
        .sessions
        .iter()
        .find(|s| s.thread == Thread::Main)
        .unwrap();
    let sub_row = report
        .sessions
        .iter()
        .find(|s| s.thread == Thread::Subagent)
        .unwrap();
    assert!(sub_row.orientation.is_none(), "subagent rows carry none");
    assert!(main_row.items.is_empty(), "the block needs no items");
    let o = main_row
        .orientation
        .clone()
        .expect("every main row has one");
    (report, o)
}

fn owin(from: i64, to: i64, kind: &str) -> ClaimWindow {
    ClaimWindow {
        from_ms: from,
        to_ms: to,
        kind: kind.into(),
        ids: vec![],
    }
}

#[test]
fn orientation_freestyle_has_no_windows_and_every_turn_before_start() {
    let (_, o) = orientation_report(Some(vec![]), false);
    assert_eq!(o.mode, "freestyle");
    assert_eq!(o.start_ms, None);
    assert_eq!(o.first_call_ms, 100);
    assert_eq!(o.context_at_first_call, 1000);
    assert_eq!(o.first_edit_ms, Some(250));
    assert_eq!(o.first_edit_path.as_deref(), Some("src/a.rs"));
    assert_eq!(o.first_edit_thread.as_deref(), Some("main"));
    assert!(!o.no_edit);
    assert!(!o.claim_open_at_report);
    let t = &o.to_first_edit;
    assert_eq!(t.calls, 2, "main-thread calls at 100 and 150");
    // turns after 100 and up to 250: 120, 180, 220
    assert_eq!((t.turns_before_start, t.turns_after_start), (3, 0));
    assert_eq!(t.project_reads.n, 1);
    assert_eq!(t.project_reads.paths, vec!["src/b.rs".to_string()]);
    assert_eq!(t.carrier_reads.n, 1);
    assert_eq!(t.outside_reads.paths, vec!["/Users/x/.claude/foo.jsonl"]);
    assert_eq!(t.searches, 1);
    assert_eq!(t.search_kinds.get("grep"), Some(&1));
}

#[test]
fn orientation_workflow_counts_a_window_opened_before_the_first_call() {
    // Approved before the first call, closed after the edit.
    let (_, o) = orientation_report(Some(vec![owin(50, 400, "approved")]), true);
    assert_eq!(o.mode, "workflow");
    assert_eq!(o.start_ms, Some(50));
    assert_eq!(o.first_edit_thread.as_deref(), Some("subagent"));
    assert!(!o.claim_open_at_report);
    assert_eq!(
        (
            o.to_first_edit.turns_before_start,
            o.to_first_edit.turns_after_start
        ),
        (0, 3)
    );
    // Start inside the span splits the turns there.
    let (_, o) = orientation_report(Some(vec![owin(150, 400, "approved")]), false);
    assert_eq!(o.mode, "workflow");
    assert_eq!(o.start_ms, Some(150));
    assert_eq!(
        (
            o.to_first_edit.turns_before_start,
            o.to_first_edit.turns_after_start
        ),
        (1, 2)
    );
}

#[test]
fn orientation_item_then_chat_when_the_window_closed_before_the_edit() {
    let (_, o) = orientation_report(Some(vec![owin(130, 200, "approved")]), false);
    assert_eq!(o.mode, "item-then-chat");
    assert_eq!(o.start_ms, Some(130));
}

#[test]
fn orientation_flags_an_open_claim_and_does_not_guess_without_windows() {
    let (_, o) = orientation_report(Some(vec![owin(130, 131, "approved")]), false);
    assert!(o.claim_open_at_report);
    let (_, o) = orientation_report(None, false);
    assert_eq!(o.mode, "unknown");
}

#[test]
fn plausible_write_target_rejects_size_words() {
    for bad in ["1.2KB", "3.4MB", "12kb", "0", "src/1.2KB.txt"] {
        assert!(!plausible_write_target(bad), "{bad}");
    }
    for good in [
        "lib.rs",
        "Main.xmlui",
        ".gitignore",
        "a/b",
        "~/x/y.md",
        "src/.env",
    ] {
        assert!(plausible_write_target(good), "{good}");
    }
}

#[test]
fn windows_spelled_write_paths_are_plausible_and_resolve() {
    assert!(plausible_write_target(r"C:\Users\x\proj\src\a.rs"));
    assert!(plausible_write_target(r"\\?\C:\proj\a.rs"));
    assert!(plausible_write_target("src/a.rs"));
    assert!(!plausible_write_target("1.2KB"));
    let writes = vec![SessionWrite {
        at_ms: 160,
        path: r"C:\proj\src\a.rs".to_string(),
        cwd: None,
        thread: Thread::Main,
    }];
    let got = first_project_edit(&writes, 0, "C:\\proj", None);
    assert_eq!(
        got.map(|(at, p, _)| (at, p)),
        Some((160, "src/a.rs".to_string()))
    );
}

#[test]
fn folder_mode_info_reads_the_marker_then_the_record() {
    let state = ledger_dir("fm-state");
    let root = ledger_dir("fm-root");
    std::fs::create_dir_all(root.join(".bram")).unwrap();
    std::fs::write(root.join(".bram/.worklist-authorization.json"), "{}").unwrap();
    let _env = crate::guard_policy::USER_STATE_ENV
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    std::env::set_var("BRAM_USER_STATE_DIR", &state);
    let marker = folder_mode_info(&root).unwrap();
    let key = crate::folder_mode_key(&root);
    let body = serde_json::json!({
        "folders": { key: { "mode": "freestyle", "chosenAtMs": 123 } }
    });
    std::fs::write(state.join("folders.json"), body.to_string()).unwrap();
    let record = folder_mode_info(&root).unwrap();
    std::fs::remove_file(root.join(".bram/.worklist-authorization.json")).unwrap();
    let neither_state = ledger_dir("fm-empty");
    std::fs::remove_file(state.join("folders.json")).unwrap();
    let undecided = folder_mode_info(&root).unwrap();
    std::env::remove_var("BRAM_USER_STATE_DIR");
    drop(neither_state);
    assert_eq!(
        (
            marker.mode.as_str(),
            marker.basis.as_str(),
            marker.chosen_at_ms
        ),
        ("workflow", "marker", None)
    );
    assert_eq!(
        (
            record.mode.as_str(),
            record.basis.as_str(),
            record.chosen_at_ms
        ),
        ("freestyle", "record", Some(123))
    );
    assert_eq!(undecided.basis, "undecided");
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&root);
}
