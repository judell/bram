#!/usr/bin/env bash
# Black-box check of Bram's first-time Setup, run against throwaway projects.
#
# Why this exists: every Setup verification in the issue record (#99, #102,
# #173, #211, #247, #249) was done by hand on a live instance, and several bugs
# shipped anyway. Setup's effects are entirely observable without the UI --
# files on disk plus GET /__enhance/status -- so they can be asserted.
#
# The technique that makes it safe: `bram <path>` takes a project root and
# there is no single-instance guard, so a full Bram can run against a temp
# directory while your working session keeps going. See
# docs/developing-bram.md, "Developing and testing the startup dance".
#
# Usage:
#   scripts/setup-harness.sh                 # all scenarios
#   scripts/setup-harness.sh pristine_git    # one scenario
#   BRAM_BIN=/path/to/bram scripts/setup-harness.sh
#     (default: target/debug/bram; under Git Bash,
#      target/x86_64-pc-windows-msvc/debug/bram.exe)
#
# Every launch runs with BRAM_USER_STATE_DIR under the work directory, so the
# mode a scenario chooses (Workflow or Freestyle, decision 2026-11-22) is
# recorded there and never in your own ~/.bram/folders.json.
#
# Exit status is the number of failed assertions (0 = all pass).

set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/bram-state.sh"
# The state folder's name under a project (.bram or resources), re-resolved on
# each call because Setup may create it mid-scenario.
state_rel() { basename "$(bram_state_dir "$1")"; }
# Git Bash detection (MINGW/MSYS/Cygwin shells), for Windows-only product behavior.
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;; *) IS_WINDOWS=0 ;; esac
# The default binary is where each platform's build puts it: build.ps1 builds
# for an explicit target triple on Windows.
if [ "$IS_WINDOWS" = 1 ]; then
  DEFAULT_BRAM_BIN="$REPO_ROOT/src-tauri/target/x86_64-pc-windows-msvc/debug/bram.exe"
else
  DEFAULT_BRAM_BIN="$REPO_ROOT/src-tauri/target/debug/bram"
fi
BRAM_BIN="${BRAM_BIN:-$DEFAULT_BRAM_BIN}"
# Git Bash's mktemp rejects the `-t` template form; give it an explicit one.
WORK_ROOT="${HARNESS_TMP:-$(mktemp -d "${TMPDIR:-/tmp}/bram-setup-harness.XXXXXX")}"
# Git Bash: Bram reports C:/... while `pwd -P` gives /c/...; cygpath -m converts.
native_path() {
  if command -v cygpath > /dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}
KEEP_ON_FAIL="${KEEP_ON_FAIL:-1}"
# harness-two-modes: every launch records its folder's mode under this
# directory, never under the real ~/.bram/. The launch functions refuse to
# run without it, so a future scenario cannot forget the isolation.
USER_STATE="$WORK_ROOT/user-state"

# HARNESS_SHOTS=<dir> (macOS): write <dir>/index.html, a narrative of the
# run that lists every scenario with its assertions, and for the `snap`
# points a screenshot of the launched Bram window with one line saying what
# it should show, so a person can review what the pane showed while the
# assertions flew by (Jon, 2026-11-22: "those tests flew by too fast and I
# saw banners I wanted to verify"; then: "list all of the tests, only some
# of which expand to images"). The window is found by the spawned PID, so
# the capture works even when the window isn't frontmost. Captures are
# scaled to HARNESS_SHOT_WIDTH pixels wide (default 1200) so the narrative
# can be checked in: site/harness/, which the Pages workflow publishes at
# https://judell.github.io/bram/harness/. Off by default; the assertions
# don't depend on it.
SHOTS="${HARNESS_SHOTS:-}"
SHOT_WIDTH="${HARNESS_SHOT_WIDTH:-1200}"
SHOT_N=0
# Per-scenario narrative parts, assembled into index.html at the end.
narrate_check() {
  [ -n "$SHOTS" ] || return 0
  mkdir -p "$SHOTS/.parts"
  printf '%s\t%s\t%s\n' "$1" "$2" "$3" >> "$SHOTS/.parts/$SCENARIO.checks"
}
html_escape() { sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }
write_narrative() {
  [ -n "$SHOTS" ] || return 0
  local out="$SHOTS/index.html" s n_ok n_bad line kind name note
  {
    printf '<!doctype html><meta charset="utf-8"><title>Startup harness narrative</title>\n'
    printf '<style>body{font:16px/1.5 -apple-system,Helvetica,Arial,sans-serif;max-width:960px;margin:2em auto;padding:0 1em;color:#222}'
    printf 'h2{margin-top:2em;font-size:1.15em}h2 .tally{font-weight:normal;color:#555;font-size:.9em;margin-left:.6em}'
    printf 'figure{margin:1em 0}img{max-width:100%%;border:1px solid #ccc;border-radius:4px;box-shadow:0 1px 4px rgba(0,0,0,.15)}'
    printf 'figcaption{font-size:.95em;margin-bottom:.4em}details{margin:.5em 0}summary{cursor:pointer;color:#555;font-size:.9em}'
    printf 'pre{background:#f6f6f6;padding:.6em .8em;border-radius:4px;font-size:.85em;overflow:auto}.bad{color:#b00020;font-weight:600}</style>\n'
    printf '<h1>Startup harness narrative</h1>\n'
    printf '<p>%s. Binary built %s. Every scenario lists its assertions; the ones that change what the pane shows carry a picture of it.</p>\n' \
      "$(printf '%d passed, %d failed' "$PASS" "$FAIL")" "$(date -r "$BRAM_BIN" 2>/dev/null | html_escape)"
    for s in "${SCENARIOS[@]}"; do
      n_ok="$(grep -c '^ok' "$SHOTS/.parts/$s.checks" 2>/dev/null || true)"
      n_bad="$(grep -c '^FAIL' "$SHOTS/.parts/$s.checks" 2>/dev/null || true)"
      printf '<section><h2>%s<span class="tally">%s ok%s</span></h2>\n' "$s" "${n_ok:-0}" "$([ "${n_bad:-0}" -gt 0 ] && printf ', <span class="bad">%s failed</span>' "$n_bad")"
      [ -f "$SHOTS/.parts/$s.figs" ] && cat "$SHOTS/.parts/$s.figs"
      if [ -f "$SHOTS/.parts/$s.checks" ]; then
        printf '<details><summary>assertions</summary><pre>'
        while IFS=$'\t' read -r kind name note; do
          if [ "$kind" = "FAIL" ]; then
            printf '<span class="bad">FAIL %s</span>' "$(printf '%s' "$name" | html_escape)"
            [ -n "$note" ] && printf '\n     %s' "$(printf '%s' "$note" | html_escape)"
            printf '\n'
          else
            printf 'ok   %s\n' "$(printf '%s' "$name" | html_escape)"
          fi
        done < "$SHOTS/.parts/$s.checks"
        printf '</pre></details>\n'
      fi
      printf '</section>\n'
    done
  } > "$out"
  rm -rf "$SHOTS/.parts"
  printf 'narrative: %s\n' "$out"
}
window_lister() {
  local bin="$WORK_ROOT/list-windows"
  [ -x "$bin" ] && { printf '%s' "$bin"; return 0; }
  command -v swiftc > /dev/null 2>&1 || return 1
  cat > "$WORK_ROOT/list-windows.swift" <<'SWIFT'
import CoreGraphics
import Foundation
let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else { exit(1) }
for w in list {
    let id = w[kCGWindowNumber as String] as? Int ?? 0
    let pid = w[kCGWindowOwnerPID as String] as? Int ?? 0
    let owner = w[kCGWindowOwnerName as String] as? String ?? ""
    let layer = w[kCGWindowLayer as String] as? Int ?? 0
    if layer != 0 { continue }
    print("\(id)\t\(pid)\t\(owner)")
}
SWIFT
  swiftc -O -o "$bin" "$WORK_ROOT/list-windows.swift" > /dev/null 2>&1 || return 1
  printf '%s' "$bin"
}
# snap <slug> <one line of what the pane should show now>
snap() {
  [ -n "$SHOTS" ] || return 0
  local slug="$1" line="$2" lister id file figs="$SHOTS/.parts/$SCENARIO.figs"
  mkdir -p "$SHOTS/.parts"
  SHOT_N=$((SHOT_N + 1))
  file="$(printf '%02d-%s-%s.png' "$SHOT_N" "$SCENARIO" "$slug")"
  # Let the pane catch up with the host: status refetches ride events, and
  # a fresh launch is still painting when the port appears.
  sleep 4
  lister="$(window_lister)" || { printf '<figure><figcaption>%s</figcaption><p><em>no capture: swiftc unavailable</em></p></figure>\n' "$(printf '%s' "$line" | html_escape)" >> "$figs"; return 0; }
  # The owner reads "bram" for the binary run directly and "Bram" from the
  # app bundle, so match the pid and the name case-blind.
  id="$("$lister" | awk -F'\t' -v p="$BRAM_PID" '$2==p && tolower($3)=="bram"{print $1; exit}')"
  if [ -n "$id" ] && /usr/sbin/screencapture -l "$id" -x "$SHOTS/$file" 2>/dev/null; then
    # Scaled for check-in; a full-size capture is ~2 MB.
    sips -Z "$SHOT_WIDTH" "$SHOTS/$file" > /dev/null 2>&1 || true
    printf '<figure><figcaption>%s</figcaption><img src="%s" alt="%s"></figure>\n' \
      "$(printf '%s' "$line" | html_escape)" "$file" "$slug" >> "$figs"
  else
    printf '<figure><figcaption>%s</figcaption><p><em>no capture: no on-screen Bram window for pid %s</em></p></figure>\n' \
      "$(printf '%s' "$line" | html_escape)" "$BRAM_PID" >> "$figs"
  fi
}

PASS=0
FAIL=0
BRAM_PID=""
BRAM_PORT=""
SCENARIO=""

ok()  { PASS=$((PASS + 1)); printf '    ok   %s\n' "$1"; narrate_check ok "$1" ""; }
bad() { FAIL=$((FAIL + 1)); printf '    FAIL %s\n' "$1"; [ $# -gt 1 ] && [ -n "$2" ] && printf '         %s\n' "$2"; narrate_check FAIL "$1" "${2:-}"; }

# check <name> <command...>  -- passes when the command succeeds
check() {
  local name="$1"; shift
  local out
  if out="$("$@" 2>&1)"; then ok "$name"; else bad "$name" "$out"; fi
}

banner() { printf '\n--- %s ---\n' "$1"; }

require_bin() {
  if [ ! -x "$BRAM_BIN" ]; then
    echo "no binary at $BRAM_BIN"
    echo "build it first:  (cd src-tauri && cargo build)"
    exit 127
  fi
  # A running process keeps its original inode, so a stale build is easy to
  # mistake for a real result. Report what we are about to run.
  printf 'binary: %s\n' "$BRAM_BIN"
  printf 'built:  %s\n' "$(date -r "$BRAM_BIN" 2>/dev/null || stat -c %y "$BRAM_BIN" 2>/dev/null)"
}

# The one place a Bram process starts. BRAM_TRACE=1 matters: traces are
# opt-in per project and a scratch project has no settings yet, so only the
# env var turns them on. BRAM_USER_STATE_DIR keeps the mode record out of the
# developer's own ~/.bram/ (harness-two-modes).
spawn_bram() {
  local dir="$1"
  if [ -z "${USER_STATE:-}" ]; then
    echo "USER_STATE unset: a launch would write the real ~/.bram/folders.json"
    exit 2
  fi
  mkdir -p "$USER_STATE"
  # BRAM_TEST_DRIVE=1 opens the POST /__test/* routes (switch, new-session,
  # turn), the headless stand-ins for the pane's agent-starting clicks.
  BRAM_TRACE=1 BRAM_TEST_DRIVE=1 BRAM_USER_STATE_DIR="$USER_STATE" "$BRAM_BIN" "$dir" > "$WORK_ROOT/$SCENARIO.log" 2>&1 &
  BRAM_PID=$!
}

# The "Which agent do you use?" answer, headless: with several agent CLIs
# installed the first wake holds the autostart to ask, and nothing that
# needs a running session (the Setup banner, Orient me, First commit)
# shows until one starts. Switching to a provider starts it.
start_agent() {
  local provider="$1" bodyf="$WORK_ROOT/$SCENARIO.switch-body"
  printf '{"provider":"%s"}' "$provider" > "$bodyf"
  curl -4 -sS --max-time 60 -X POST -H 'Content-Type: application/json' \
    --data @"$bodyf" "http://127.0.0.1:$BRAM_PORT/__test/switch" > /dev/null
}

# One ask at a time (pane rule, 2026-11-22): the offers that send a turn
# wait for a session that postdates Setup. The host facts the pane reads.
assert_session_postdates_setup() {
  local i launched setup
  for i in $(seq 1 60); do
    launched="$(status_field agentLaunchedAtMs)"; setup="$(status_field lastSetup.atMs)"
    if [ "$launched" != "null" ] && [ "$setup" != "null" ] && [ "$launched" -gt "$setup" ] 2>/dev/null; then
      ok "a session postdates Setup (launched $launched > setup $setup)"
      return 0
    fi
    sleep 1
  done
  bad "a session postdates Setup" "launched=$launched setup=$setup after 60s"
  return 1
}

launch() {
  local dir="$1"
  # The optional second argument names the state folder to watch for the port
  # file, for a launch whose answer isn't bram_state_dir's (a foreign .bram/,
  # #469: the sourced bram-state.sh still adopts any .bram/).
  local sd="${2:-}"
  spawn_bram "$dir"
  local i
  for i in $(seq 1 80); do
    local sdir="${sd:+$dir/$sd}"; [ -n "$sdir" ] || sdir="$(bram_state_dir "$dir")"
    if [ -f "$sdir/.bram-port" ]; then
      BRAM_PORT="$(cat "$sdir/.bram-port" 2>/dev/null)"
      [ -n "$BRAM_PORT" ] && sleep 1 && return 0
    fi
    kill -0 "$BRAM_PID" 2>/dev/null || { bad "launch" "process exited; see $WORK_ROOT/$SCENARIO.log"; return 1; }
    sleep 0.5
  done
  bad "launch" "no port file after 40s; see $WORK_ROOT/$SCENARIO.log"
  return 1
}

# issue-448: a launch outside a project folder (not a git repo's root) writes
# no port file, so its port comes from the "[bram] loopback port=" line Bram
# prints on stderr. Ready once /__enhance/status answers.
launch_refused() {
  local dir="$1"
  spawn_bram "$dir"
  local i
  for i in $(seq 1 80); do
    BRAM_PORT="$(sed -n 's/^\[bram\] loopback port=\([0-9]*\).*/\1/p' "$WORK_ROOT/$SCENARIO.log" | head -1)"
    if [ -n "$BRAM_PORT" ] && api "__enhance/status" > /dev/null 2>&1; then
      sleep 2
      return 0
    fi
    kill -0 "$BRAM_PID" 2>/dev/null || { bad "launch" "process exited; see $WORK_ROOT/$SCENARIO.log"; return 1; }
    sleep 0.5
  done
  bad "launch" "no loopback port after 40s; see $WORK_ROOT/$SCENARIO.log"
  return 1
}

# A refused launch starts and writes nothing: no Setup files, no startup
# scaffold, no agent.
assert_refused() {
  local dir="$1" kind="$2" got p written=""
  got="$(status_field projectFolder.kind)"
  if [ "$got" = "$kind" ]; then
    ok "projectFolder.kind is $kind"
  else
    bad "projectFolder.kind is $kind" "got: $got"
  fi
  if grep -q "op=autostart-held reason=$kind" "$WORK_ROOT/$SCENARIO.log"; then
    ok "autostart held ($kind)"
  else
    bad "autostart held ($kind)" "no op=autostart-held line in $WORK_ROOT/$SCENARIO.log"
  fi
  for p in resources .bram .claude AGENTS.md CLAUDE.md .bram.json; do
    [ -e "$dir/$p" ] && written="$written $p"
  done
  if [ -z "$written" ]; then
    ok "nothing written in $(basename "$dir")"
  else
    bad "nothing written in $(basename "$dir")" "found:$written"
  fi
}

# Kill only the PID we spawned -- never pkill, which would take down the
# developer's own Bram.
shutdown_bram() {
  [ -n "$BRAM_PID" ] || return 0
  kill "$BRAM_PID" 2>/dev/null
  wait "$BRAM_PID" 2>/dev/null
  BRAM_PID=""
  BRAM_PORT=""
}

api() { curl -4 -sS --max-time 20 "http://127.0.0.1:$BRAM_PORT/$1"; }
status_field() { api "__enhance/status" | jq -r ".$1"; }

assert_field() {
  local field="$1" want="$2" note="${3:-}"
  local got; got="$(status_field "$field")"
  if [ "$got" = "$want" ]; then ok "$field == $want"; else bad "$field == $want (got: $got)" "$note"; fi
}

assert_file() {
  local dir="$1" rel="$2"
  if [ -e "$dir/$rel" ]; then ok "seeded $rel"; else bad "seeded $rel" "missing"; fi
}

# Fingerprint everything Setup owns. The state folder (.bram/ or resources/)
# is excluded: the port file, port sidecar and traces legitimately change
# between runs.
fingerprint() {
  local dir="$1"
  (cd "$dir" && find . -type f \
      -not -path './resources/*' -not -path './.bram/*' -not -path './.git/*' \
      -print0 2>/dev/null | sort -z | xargs -0 shasum 2>/dev/null)
}

run_setup() { api "__enhance/run?force=true" > /dev/null; }

# harness-two-modes: the first-wake chooser's click, headless. Prints the
# response so a scenario can inspect it.
choose_mode() {
  local mode="$1" bodyf="$WORK_ROOT/$SCENARIO.mode-body"
  printf '{"mode":"%s"}' "$mode" > "$bodyf"
  curl -4 -sS --max-time 120 -X POST -H 'Content-Type: application/json' \
    --data @"$bodyf" "http://127.0.0.1:$BRAM_PORT/__mode"
}

# The recorded mode for a folder, from the isolated user-state record; the
# host keys it by the folder's canonical path.
recorded_mode() {
  local key; key="$(native_path "$(cd "$1" && pwd -P)")"
  jq -r --arg k "$key" '.folders[$k].mode // "none"' "$USER_STATE/folders.json" 2>/dev/null || echo none
}

assert_recorded_mode() {
  local dir="$1" want="$2" got; got="$(recorded_mode "$dir")"
  if [ "$got" = "$want" ]; then ok "record says $want"; else bad "record says $want" "got: $got ($USER_STATE/folders.json)"; fi
}

# Freestyle and the undecided wake seed nothing: Bram's own state folder
# (port, trace) is the only new thing in the folder.
assert_nothing_seeded() {
  local dir="$1" p written=""
  for p in resources .claude AGENTS.md CLAUDE.md .bram.json .opencode .agents; do
    [ -e "$dir/$p" ] && written="$written $p"
  done
  if [ -z "$written" ]; then ok "nothing seeded in $(basename "$dir")"; else bad "nothing seeded in $(basename "$dir")" "found:$written"; fi
}

# first-run-sequence-greeting-vs-setup: Setup now runs automatically inside
# pty_spawn, before the agent autostart. The trace is the observable record of
# that decision; poll briefly because the PTY spawn can trail the port bind.
assert_trace() {
  local dir="$1" pattern="$2" name="$3"
  local i
  for i in $(seq 1 20); do
    if grep -q "$pattern" "$(bram_state_dir "$dir")/bram-traces/bram-trace.log" 2>/dev/null; then
      ok "$name"
      return 0
    fi
    sleep 0.5
  done
  bad "$name" "no line matching: $pattern"
  return 1
}

# ---------------------------------------------------------------------------
# Shared assertion table. Everything here traces to a bug the issue record
# actually caught; see the worklist draft setup-verification-harness.md.
# ---------------------------------------------------------------------------
assert_setup_landed() {
  local dir="$1"

  # core_installed keys on this file (lib.rs:33509).
  assert_file "$dir" "$(state_rel "$dir")/.worklist-authorization.json"
  assert_file "$dir" ".claude/bram-conventions.md"
  assert_file "$dir" ".claude/settings.json"
  assert_file "$dir" "AGENTS.md"
  assert_file "$dir" "CLAUDE.md"

  # retire-python-hooks-rust-only: Setup installs NO Python hook scripts,
  # and deletes previously installed ones once unreferenced. Presence after
  # a fresh Setup is the failure.
  for retired in ".claude/hooks/claude-worklist-guard.py" ".claude/hooks/claude-permission-menu-hook.py"; do
    if [ -e "$dir/$retired" ]; then
      bad "retired Python hook absent: $retired" "present after Setup"
    else
      ok "retired Python hook absent: $retired"
    fi
  done

  # The deciding registration is the bram-guard link, not python.
  if grep -q "bram-guard" "$dir/.claude/settings.local.json" 2>/dev/null; then
    ok "bram-guard registered in settings.local.json"
  else
    bad "bram-guard registered in settings.local.json" "no bram-guard command found"
  fi
  if grep -qE "python|\.py" "$dir/.claude/settings.local.json" 2>/dev/null; then
    bad "no python commands in settings.local.json" "$(grep -oE '"command":[^,]*' "$dir/.claude/settings.local.json" | head -3)"
  else
    ok "no python commands in settings.local.json"
  fi

  # #247: claude_installed was lenient, so the button never surfaced.
  assert_field enhanced true
  assert_field claudeNeedsSetup false
  assert_field codexNeedsSetup false

  # opencode-worklist-guard: the guard plugin is seeded where OpenCode is
  # installed (opencode_plugin_wanted keys on its CLI) and nowhere else, so
  # projects that never run OpenCode get no .opencode/ directory.
  assert_field opencodeNeedsSetup false
  if command -v opencode > /dev/null 2>&1; then
    assert_file "$dir" ".opencode/plugins/bram.js"
    if cmp -s "$dir/.opencode/plugins/bram.js" "$REPO_ROOT/app/__shell/opencode/bram-plugin.js"; then
      ok "OpenCode plugin matches the bundle"
    else
      bad "OpenCode plugin matches the bundle" "seeded copy differs from app/__shell/opencode/bram-plugin.js"
    fi
    # opencode-signature-and-conventions: OpenCode loads the conventions
    # through its `instructions` config, not the AGENTS.md pointer.
    if jq -e '.instructions | index(".claude/bram-conventions.md")' \
         "$dir/.opencode/opencode.json" > /dev/null 2>&1; then
      ok "OpenCode instructions list the conventions"
    else
      bad "OpenCode instructions list the conventions" "$(cat "$dir/.opencode/opencode.json" 2>/dev/null | head -5)"
    fi
  elif [ -e "$dir/.opencode" ]; then
    bad "no .opencode/ without OpenCode" "Setup created it with no opencode on PATH"
  else
    ok "no .opencode/ without OpenCode"
  fi

  # antigravity-worklist-guard: Bram's guard group is seeded into
  # .agents/hooks.json where agy is installed (antigravity_hooks_wanted keys
  # on its CLI) and nowhere else. assert_idempotent's fingerprint covers the
  # file, so a second Setup must leave it byte-identical.
  assert_field antigravityNeedsSetup false
  if command -v agy > /dev/null 2>&1; then
    assert_file "$dir" ".agents/hooks.json"
    # The command wraps the guard so that no decision (an older guard that
    # doesn't know the hook) becomes a deny; agy lets empty output through.
    # Mirrors antigravity_guard_command (src-tauri/src/lib.rs): on Windows the
    # command is `<exe> guard antigravity-worklist || type <deny file>`, so the
    # deny is in the file Setup writes, not inline.
    local agy_deny='and (.hooks[0].command | contains("\"decision\":\"deny\""))'
    [ "$IS_WINDOWS" = 1 ] && agy_deny='and (.hooks[0].command | contains("\"decision\":\"deny\"") | not)
                and (.hooks[0].command | contains(" || type "))'
    if jq -e ".[\"bram-worklist-guard\"].PreToolUse[0]
              | (.matcher == \"^(write_file|edit_file|run_command|call_mcp_tool|invoke_subagent|send_message)\$\")
                and (.hooks[0].command | contains(\"guard antigravity-worklist\"))
                $agy_deny" \
         "$dir/.agents/hooks.json" > /dev/null 2>&1; then
      ok "Antigravity hooks register the guard"
    else
      bad "Antigravity hooks register the guard" "$(head -12 "$dir/.agents/hooks.json" 2>/dev/null)"
    fi
    if [ "$IS_WINDOWS" = 1 ]; then
      # The file the Windows command prints when the guard fails must exist
      # and hold a deny, or a crashed guard lets the tool call through.
      local agy_deny_file
      agy_deny_file="$(jq -r '.["bram-worklist-guard"].PreToolUse[0].hooks[0].command | sub("^.* \\|\\| type "; "")' \
        "$dir/.agents/hooks.json" 2>/dev/null)"
      if [ -n "$agy_deny_file" ] && grep -q '"decision":"deny"' "$(cygpath -u "$agy_deny_file")" 2>/dev/null; then
        ok "Antigravity's Windows deny file exists and denies"
      else
        bad "Antigravity's Windows deny file exists and denies" "${agy_deny_file:-no deny file in the hook command}"
      fi
    fi
    # antigravity-signature-and-conventions: agy loads the conventions as
    # always-on rules, cut in two to fit its 24,000-byte limit, which it
    # enforces by truncating silently. Each slice must fit, and the slices
    # minus their six header lines must give back the seeded conventions.
    # assert_idempotent then covers a second Setup leaving them byte-identical.
    assert_field antigravityRulesCurrent true
    local slice slices_ok=1 slice_bad=""
    for slice in "$dir/.agents/rules/bram-conventions-1.md" "$dir/.agents/rules/bram-conventions-2.md"; do
      if [ ! -f "$slice" ]; then
        slices_ok=0; slice_bad="$slice_bad missing:${slice##*/}"
      elif [ "$(wc -c < "$slice")" -gt 24000 ]; then
        slices_ok=0; slice_bad="$slice_bad over-24000:${slice##*/}"
      elif [ "$(sed -n 2p "$slice")" != "trigger: always_on" ]; then
        slices_ok=0; slice_bad="$slice_bad no-trigger:${slice##*/}"
      fi
    done
    if [ "$slices_ok" = 1 ]; then
      ok "Antigravity rules: two always-on slices within 24,000 bytes"
    else
      bad "Antigravity rules: two always-on slices within 24,000 bytes" "$slice_bad"
    fi
    if [ -e "$dir/.agents/rules/bram-conventions-3.md" ]; then
      bad "Antigravity rules: no third slice" "bram-conventions-3.md present"
    fi
    if { tail -n +7 "$dir/.agents/rules/bram-conventions-1.md"; tail -n +7 "$dir/.agents/rules/bram-conventions-2.md"; } 2>/dev/null \
         | cmp -s - "$dir/.claude/bram-conventions.md"; then
      ok "Antigravity rules reassemble the seeded conventions"
    else
      bad "Antigravity rules reassemble the seeded conventions" "slices minus headers differ from .claude/bram-conventions.md"
    fi
  elif [ -e "$dir/.agents/hooks.json" ] || [ -e "$dir/.agents/rules" ]; then
    bad "no .agents/ seeding without agy" "Setup created .agents/ files with no agy on PATH"
  else
    ok "no .agents/ seeding without agy"
  fi

  # Tonight's bug: firstRun keys on .bram.json (lib.rs:33551 / 21336), which
  # Setup does not write, so the "first time in this repo" banner survives a
  # successful Setup. Same shape as #211.
  assert_field firstRun false "firstRun and needsSetup answer different questions and disagree here"

  # #249: machine-specific absolute interpreter paths must not reach the
  # tracked settings file.
  if grep -qE '"command"[^"]*"[A-Za-z]:\\\\|/Users/[^"]*/python|/usr/local/bin/python[0-9.]*"' \
       "$dir/.claude/settings.json" 2>/dev/null; then
    bad "no machine-specific interpreter in tracked settings.json" "$(grep -o '"command":[^,]*' "$dir/.claude/settings.json" | head -3)"
  else
    ok "no machine-specific interpreter in tracked settings.json"
  fi

  # #227: legacy generic names are pruned only when unreferenced.
  if [ -e "$dir/.claude/hooks/worklist-guard.py" ] || [ -e "$dir/.claude/hooks/permission-menu-hook.py" ]; then
    if grep -q "hooks/worklist-guard.py\|hooks/permission-menu-hook.py" \
         "$dir/.claude/settings.json" "$dir/.claude/settings.local.json" 2>/dev/null; then
      ok "legacy hook shim retained while still referenced"
    else
      bad "legacy hook shim pruned when unreferenced" "shim present with no settings reference"
    fi
  else
    ok "no stale legacy hook shims"
  fi
}

assert_idempotent() {
  local dir="$1"
  local before after
  before="$(fingerprint "$dir")"
  run_setup
  sleep 1
  after="$(fingerprint "$dir")"
  if [ "$before" = "$after" ]; then
    ok "second Setup is byte-idempotent"
  else
    bad "second Setup is byte-idempotent" "$(diff <(echo "$before") <(echo "$after") | head -8)"
  fi
}

# ---------------------------------------------------------------------------
# Scenarios. Most historical failures were about the STARTING state, not the
# happy path, which is why these vary the fixture rather than the steps.
# ---------------------------------------------------------------------------

# harness-two-modes (decision 2026-11-22, #513, #514): a folder that isn't in
# a git repository is a project folder. Bram wakes, asks how to work, and
# seeds nothing until told. These three replace pristine_nogit, which
# asserted the issue-448 refusal that no longer exists.
nogit_project() {
  local dir="$1"; mkdir -p "$dir"
  printf '# scratch\n' > "$dir/README.md"
}

assert_undecided_wake() {
  local dir="$1"
  assert_field projectFolder.kind not-git
  assert_field mode undecided
  assert_trace "$dir" "\[auto-setup\] op=skip reason=mode-undecided" "auto-setup skipped: mode undecided"
  check "Bram's state folder exists" test -d "$dir/.bram"
  check "no .git created by the wake" test ! -e "$dir/.git"
  assert_nothing_seeded "$dir"
  assert_recorded_mode "$dir" none
}

scenario_nogit_undecided() {
  local dir="$WORK_ROOT/nogit_undecided"; nogit_project "$dir"
  launch "$dir" || return
  # Snaps picture only what a person hasn't seen earlier in the sequence
  # (Jon, 2026-11-22); every scenario still asserts, pictured or not.
  snap wake "A plain folder, first wake: the chooser at the top of the Transcript (the Workflow card offers to create a repo), the undecided greeting, nothing seeded."
  assert_undecided_wake "$dir"
  shutdown_bram
}

scenario_nogit_freestyle() {
  local dir="$WORK_ROOT/nogit_freestyle"; nogit_project "$dir"
  launch "$dir" || return
  assert_undecided_wake "$dir"
  local resp; resp="$(choose_mode freestyle)"
  snap chosen "Freestyle chosen: the chooser gone, the freestyle note and greeting, no Setup banner."
  if [ "$(printf '%s' "$resp" | jq -r .mode)" = "freestyle" ] && [ "$(printf '%s' "$resp" | jq -r .ran)" = "null" ]; then
    ok "freestyle chosen, nothing ran"
  else
    bad "freestyle chosen, nothing ran" "got: $resp"
  fi
  sleep 1
  assert_field mode freestyle
  assert_recorded_mode "$dir" freestyle
  assert_trace "$dir" "\[mode\] op=chose mode=freestyle" "choice traced"
  assert_nothing_seeded "$dir"
  check "still no .git" test ! -e "$dir/.git"
  # The record outlives the process: a second launch reads it and skips
  # Setup for that reason, without asking again.
  shutdown_bram
  launch "$dir" || return
  assert_field mode freestyle
  assert_trace "$dir" "\[auto-setup\] op=skip reason=freestyle" "second launch skips Setup: freestyle"
  assert_nothing_seeded "$dir"
  shutdown_bram
}

scenario_nogit_workflow() {
  local dir="$WORK_ROOT/nogit_workflow"; nogit_project "$dir"
  launch "$dir" || return
  assert_undecided_wake "$dir"
  local resp; resp="$(choose_mode workflow)"
  if [ "$(printf '%s' "$resp" | jq -r .mode)" = "workflow" ] && [ "$(printf '%s' "$resp" | jq -r '.ran.ok // .ran.enhanced // "x"')" != "x" ]; then
    ok "workflow chosen, Setup ran"
  else
    bad "workflow chosen, Setup ran" "got: $(printf '%s' "$resp" | head -c 300)"
  fi
  sleep 1
  check "git init ran" test -d "$dir/.git"
  assert_trace "$dir" "\[mode\] op=git-init" "git init traced"
  assert_trace "$dir" "\[mode\] op=chose mode=workflow" "choice traced"
  assert_field mode workflow
  assert_field modeCreatedRepo true
  # The repo has no commits, which is what the First commit offer keys on.
  assert_field repoUnborn true
  assert_recorded_mode "$dir" workflow
  start_agent claude
  assert_session_postdates_setup
  snap first-commit "Agent started after Setup on the new repo: the First commit offer under the greeting."
  assert_setup_landed "$dir"
  # setup-self-ignores-claude: Setup's files in .claude/ ignore themselves,
  # one anchored line per seeded entry and per bundled skill, so the first
  # commit never asks about them; a file of the user's there stays visible.
  local expected_ignore
  expected_ignore="$(printf '/.gitignore\n/bram-conventions.md\n/bram-reference/\n/settings.json\n/settings.local.json\n/skills/loose-ends/\n')"
  if [ -f "$dir/.claude/.gitignore" ] && [ "$(cat "$dir/.claude/.gitignore")" = "$expected_ignore" ]; then
    ok ".claude/.gitignore written with Setup's entries"
  else
    bad ".claude/.gitignore written with Setup's entries" "got: $(cat "$dir/.claude/.gitignore" 2>&1 | tr '\n' ' ')"
  fi
  check "nothing under .claude untracked" test -z "$(git -C "$dir" status --porcelain -- .claude)"
  mkdir -p "$dir/.claude/commands"
  printf '# probe\n' > "$dir/.claude/commands/probe.md"
  # -uall: without it git folds the untracked folder to `?? .claude/commands/`.
  check "a user file under .claude stays visible" test "$(git -C "$dir" status --porcelain -uall -- .claude)" = "?? .claude/commands/probe.md"
  assert_idempotent "$dir"
  shutdown_bram
}

scenario_subfolder() {
  # issue-448: a folder inside a repo is named as a subfolder, never silently
  # swapped for the repo root, and nothing is written in either.
  local repo="$WORK_ROOT/subfolder_repo"
  local dir="$repo/src"
  mkdir -p "$dir"
  git -C "$repo" init -q
  printf '# repo\n' > "$repo/README.md"
  launch_refused "$dir" || return
  snap refused "A folder inside a repo but not its root: refused, named as a subfolder, nothing written; no chooser."
  assert_refused "$dir" "subfolder"
  local top; top="$(status_field projectFolder.toplevel)"
  if [ "$top" = "$(native_path "$(cd "$repo" && pwd -P)")" ]; then
    ok "toplevel names the repo root"
  else
    bad "toplevel names the repo root" "got: $top"
  fi
  local p written=""
  for p in resources .bram .claude AGENTS.md .bram.json; do
    [ -e "$repo/$p" ] && written="$written $p"
  done
  if [ -z "$written" ]; then ok "nothing written at the repo root"; else bad "nothing written at the repo root" "found:$written"; fi
  shutdown_bram
}

scenario_pristine_git() {
  local dir="$WORK_ROOT/pristine_git"; mkdir -p "$dir"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  git -C "$dir" add -A
  git -C "$dir" -c user.email=h@h -c user.name=harness commit -qm init
  launch "$dir" || return
  # #513 (decision 2026-11-22): Setup no longer runs unasked on an unseen
  # repo; the first wake asks, and the workflow choice is what runs it.
  assert_trace "$dir" "\[auto-setup\] op=skip reason=mode-undecided" "auto-setup skipped on first launch: mode undecided"
  assert_field mode undecided
  check "nothing seeded before the choice" test ! -e "$dir/.claude"
  choose_mode workflow > /dev/null
  sleep 1
  assert_field mode workflow
  assert_field lastSetup.source mode
  start_agent claude
  assert_session_postdates_setup
  snap orient "Agent chosen and started after Setup: Orient me offered, no Setup banner (the session already has the instructions)."
  assert_field modeCreatedRepo false "an existing repo is not one the choice created"
  assert_recorded_mode "$dir" workflow
  assert_setup_landed "$dir"

  # #249's real failure: Setup must not leave TRACKED files modified. Untracked
  # seeded files are expected on a fresh project, so this checks tracked only.
  check "no tracked files modified by Setup" git -C "$dir" diff --quiet
  # new-repo-orientation: the playbook is seeded stamped; the template ships
  # in a subfolder, verbatim (a stamp would break arch.js).
  check "orientation playbook seeded" test -f "$dir/.claude/bram-reference/orientation.md"
  check "orientation template seeded" test -f "$dir/.claude/bram-reference/orientation-template/architecture/01-system.mmd"
  check "template copied unstamped" bash -c "! head -c 11 '$dir/.claude/bram-reference/orientation-template/arch.js' | grep -q 'bram v'"
  assert_idempotent "$dir"
  shutdown_bram
}

scenario_already_setup() {
  # The cross-machine case from #249: seeded files committed, Setup run again.
  local dir="$WORK_ROOT/already_setup"; mkdir -p "$dir"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  # Traces and the port sidecar are runtime state, not Setup output, and a real
  # managed project does not track them (the bram repo keeps
  # resources/bram-traces/ untracked). Committing them would make this
  # scenario fail on its own live trace writes rather than on Setup churn.
  printf 'resources/bram-traces/\nresources/.bram-port*\n.bram/bram-traces/\n.bram/.bram-port*\n' > "$dir/.gitignore"
  git -C "$dir" add -A
  git -C "$dir" -c user.email=h@h -c user.name=harness commit -qm init
  launch "$dir" || return
  run_setup; sleep 1
  git -C "$dir" add -A
  git -C "$dir" -c user.email=h@h -c user.name=harness commit -qm "setup output"
  run_setup; sleep 1
  check "re-running Setup leaves the tree clean" git -C "$dir" diff --quiet
  assert_field firstRun false
  assert_field claudeNeedsSetup false
  # harness-two-modes: a folder carrying Bram's marker with no mode record
  # (set up before the chooser existed, or on another machine) is workflow
  # without being asked.
  assert_field mode workflow "marker with no record resolves to workflow"
  assert_recorded_mode "$dir" none
  shutdown_bram
}

# issue-469-retire-resources: the held start. When the startup move can't run
# and Bram's state is still in resources/, the launch holds: like issue-448's
# refusals it writes no port file, no trace and no .bram/, starts no agent and
# runs no Setup, so its port comes from stderr (launch_refused). Step 2: a
# state write while held is refused with 409 {"ok":false,"held":<obstacle>},
# and the pane reads the held board from resources/.

# The bytes of a folder, for before/after.
tree_sum() { (cd "$1" && find . -type f -exec shasum {} + | sort | shasum); }

# A repo whose resources/ holds a live Bram board. Git ignores resources/, so
# nothing there is tracked. With "mixed", a file that isn't Bram's sits beside
# the board, so the move needs the user's answer.
legacy_board_project() {
  local dir="$1" shape="$2"
  mkdir -p "$dir/resources/worklist-drafts"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  printf 'resources/\n' > "$dir/.gitignore"
  printf '{"description":"live","items":[{"id":"live-item","status":"proposed","files":["README.md"]},{"id":"second-item","status":"proposed","files":["README.md"]}],"version":3}\n' > "$dir/resources/worklist.json"
  printf '# Before\n\nx\n\n# After\n\ny\n' > "$dir/resources/worklist-drafts/live-item.md"
  [ "$shape" = "mixed" ] && printf 'png\n' > "$dir/resources/logo.png"
  git -C "$dir" add -A
  git -C "$dir" -c user.email=h@h -c user.name=harness commit -qm init
}

# What every held start must show, whatever the obstacle.
assert_held() {
  local dir="$1" obstacle="$2" before_res="$3" got p written=""
  got="$(status_field projectFolder.kind)"
  if [ "$got" = "state-held" ]; then ok "projectFolder.kind is state-held"; else bad "projectFolder.kind is state-held" "got: $got"; fi
  got="$(status_field projectFolder.obstacle)"
  if [ "$got" = "$obstacle" ]; then ok "obstacle is $obstacle"; else bad "obstacle is $obstacle" "got: $got"; fi
  if grep -q "op=autostart-held reason=state-held obstacle=$obstacle" "$WORK_ROOT/$SCENARIO.log"; then
    ok "autostart held (state-held)"
  else
    bad "autostart held (state-held)" "no op=autostart-held line in $WORK_ROOT/$SCENARIO.log"
  fi
  if grep -q "op=held .*obstacle=$obstacle" "$dir/.git/bram/state-hold.log" 2>/dev/null; then
    ok "hold recorded in .git/bram/state-hold.log"
  else
    bad "hold recorded in .git/bram/state-hold.log" "missing"
  fi
  # A state write is refused, names the hold, and creates nothing.
  local body code
  # Git Bash: curl can't write to /dev/stdout (error 23), so use a temp file.
  local bodyf="$WORK_ROOT/$SCENARIO.409body"
  code="$(curl -4 -sS --max-time 20 -o "$bodyf" -w '%{http_code}' -X POST \
    -H 'Content-Type: application/json' --data '{"ids":["second-item","live-item"]}' \
    "http://127.0.0.1:$BRAM_PORT/__worklist/reorder")"
  body="$(cat "$bodyf" 2>/dev/null)"
  if [ "$code" = "409" ] && [ "$(printf '%s' "$body" | jq -r .held)" = "$obstacle" ]; then
    ok "a state write is refused with 409 held=$obstacle"
  else
    bad "a state write is refused with 409 held=$obstacle" "got: $code $body"
  fi
  if grep -q "\[state-hold\] op=refuse-write method=POST path=/__worklist/reorder obstacle=$obstacle" "$WORK_ROOT/$SCENARIO.log"; then
    ok "the refusal is on stderr"
  else
    bad "the refusal is on stderr" "no op=refuse-write line"
  fi
  for p in .claude AGENTS.md CLAUDE.md .bram.json resources/.bram-port resources/bram-traces; do
    [ -e "$dir/$p" ] && written="$written $p"
  done
  if [ -z "$written" ]; then ok "nothing written (port, trace, Setup)"; else bad "nothing written (port, trace, Setup)" "found:$written"; fi
  if [ "$(tree_sum "$dir/resources")" = "$before_res" ]; then
    ok "resources/ byte-identical"
  else
    bad "resources/ byte-identical" "changed"
  fi
  check "tracked tree unchanged" git -C "$dir" diff --quiet
}

scenario_held_mixed() {
  local dir="$WORK_ROOT/held_mixed"; mkdir -p "$dir"
  legacy_board_project "$dir" mixed
  local before; before="$(tree_sum "$dir/resources")"
  launch_refused "$dir" || return
  snap held "A live board in resources/ beside a file that isn't Bram's: the start holds and asks about the move; the held board still reads."
  assert_held "$dir" mixed "$before"
  check "no .bram/ created" test ! -e "$dir/.bram"
  # The pane reads the held board from resources/.
  local items; items="$(api __worklist | jq -r '[.items[].id] | join(",")')"
  if [ "$items" = "live-item,second-item" ]; then ok "the held board reads from resources/"; else bad "the held board reads from resources/" "got: $items"; fi
  local offer; offer="$(status_field projectFolder.retry.needsChoice)"
  if [ "$offer" = "true" ]; then ok "retry asks for the move answer"; else bad "retry asks for the move answer" "got: $offer"; fi
  shutdown_bram
}

scenario_plain_legacy_moves() {
  # A board with nothing but Bram's files moves at startup and runs on .bram/.
  local dir="$WORK_ROOT/plain_legacy_moves"; mkdir -p "$dir"
  legacy_board_project "$dir" plain
  launch "$dir" .bram || return
  check "resources/ moved away" test ! -e "$dir/resources"
  check ".bram/ carries .migrated-from" test -f "$dir/.bram/.migrated-from"
  check "board moved into .bram/" grep -q live-item "$dir/.bram/worklist.json"
  assert_trace "$dir" "\[state-migrate\] op=moved" "traces op=moved"
  local got; got="$(status_field projectFolder.kind)"
  if [ "$got" = "ok" ]; then ok "projectFolder.kind is ok"; else bad "projectFolder.kind is ok" "got: $got"; fi
  shutdown_bram
}

# judell/bram#469 (Andrew's CodeExam): a `.bram/` of another tool's index files,
# no Bram marker, beside a live board in resources/. Since step 1 of
# issue-469-retire-resources that start holds (obstacle foreign-dot-bram):
# Bram neither runs on resources/ nor writes into `.bram/`. The variant
# "damaged" is the state 0.8.5 and 0.8.6 left behind: Bram's own files already
# written into the unmarked folder; they are left alone, not adopted.
foreign_dot_bram_project() {
  local dir="$1" i
  mkdir -p "$dir/resources/worklist-drafts" "$dir/.bram"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  printf 'resources/\n.bram/\n' > "$dir/.gitignore"
  printf '{"description":"live","items":[{"id":"live-item","status":"proposed","files":["README.md"]},{"id":"second-item","status":"proposed","files":["README.md"]}],"version":3}\n' > "$dir/resources/worklist.json"
  printf '# Before\n\nx\n\n# After\n\ny\n' > "$dir/resources/worklist-drafts/live-item.md"
  for i in 1 2 3; do printf '{"index":%s}\n' "$i" > "$dir/.bram/index-$i.json"; done
  git -C "$dir" add -A
  git -C "$dir" -c user.email=h@h -c user.name=harness commit -qm init
}

assert_foreign_dot_bram() {
  local dir="$1" before="$2" before_res="$3"
  assert_held "$dir" foreign-dot-bram "$before_res"
  check "no .gitignore or .migrated-from written into .bram/" bash -c "test ! -e '$dir/.bram/.gitignore' && test ! -e '$dir/.bram/.migrated-from'"
  if [ "$before" = "$(tree_sum "$dir/.bram")" ]; then ok ".bram/ contents unchanged"; else bad ".bram/ contents unchanged" "before/after differ"; fi
  local f; f="$(api __state-dir/plan | jq -r '.foreignDotBram')"
  if [ "$f" = "true" ]; then ok "state-dir plan reports foreignDotBram"; else bad "state-dir plan reports foreignDotBram" "got: $f"; fi
}

scenario_foreign_dot_bram() {
  local dir="$WORK_ROOT/foreign_dot_bram"; mkdir -p "$dir"
  foreign_dot_bram_project "$dir"
  local before before_res
  before="$(tree_sum "$dir/.bram")"; before_res="$(tree_sum "$dir/resources")"
  launch_refused "$dir" || return
  snap held "Another tool's .bram/ with no Bram marker: the start holds (foreign-dot-bram) and writes nothing."
  assert_foreign_dot_bram "$dir" "$before" "$before_res"
  shutdown_bram
}

scenario_foreign_dot_bram_damaged() {
  local dir="$WORK_ROOT/foreign_dot_bram_damaged"; mkdir -p "$dir"
  foreign_dot_bram_project "$dir"
  # What 0.8.5/0.8.6 wrote into the unmarked folder.
  printf '{"description":"","items":[],"version":1}\n' > "$dir/.bram/worklist.json"
  printf '{}\n' > "$dir/.bram/.worklist-authorization.json"
  printf '{}\n' > "$dir/.bram/settings.json"
  printf '1\n' > "$dir/.bram/.bram-port"
  local before before_res
  before="$(tree_sum "$dir/.bram")"; before_res="$(tree_sum "$dir/resources")"
  launch_refused "$dir" || return
  # The damaged folder must not have gained, lost or changed a file.
  assert_foreign_dot_bram "$dir" "$before" "$before_res"
  shutdown_bram
}

# judell/bram#522: Bram's own `.bram/` from an older version, no marker: a live
# board and its drafts, no resources/. The start holds with its own obstacle
# (unmarked-bram, not foreign-dot-bram), nothing is written into `.bram/`, and
# the state-dir plan says unmarkedBram, not foreignDotBram. The banner's
# "Mark it as Bram's" (migrate-relaunch under this hold) relaunches Bram, so
# the harness leaves that click to the demo starter.
scenario_unmarked_bram() {
  local dir="$WORK_ROOT/unmarked_bram"; mkdir -p "$dir/.bram/worklist-drafts"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  printf '.bram/\n' > "$dir/.gitignore"
  printf '{"description":"live","items":[{"id":"live-item","status":"proposed","files":["README.md"]}],"version":3}\n' > "$dir/.bram/worklist.json"
  printf '# Before\n\nx\n\n# After\n\ny\n' > "$dir/.bram/worklist-drafts/live-item.md"
  printf '{}\n' > "$dir/.bram/.worklist-authorization.json"
  git -C "$dir" add -A
  git -C "$dir" -c user.email=h@h -c user.name=harness commit -qm init
  local before; before="$(tree_sum "$dir/.bram")"
  launch_refused "$dir" || return
  snap held "Bram's own .bram/ with no marker: the start holds (unmarked-bram) and offers Mark it as Bram's; nothing is written."
  assert_held "$dir" unmarked-bram "$(tree_sum "$dir/resources")"
  check "no resources/ created" test ! -e "$dir/resources"
  check "no .gitignore or .migrated-from written into .bram/" bash -c "test ! -e '$dir/.bram/.gitignore' && test ! -e '$dir/.bram/.migrated-from'"
  if [ "$before" = "$(tree_sum "$dir/.bram")" ]; then ok ".bram/ contents unchanged"; else bad ".bram/ contents unchanged" "before/after differ"; fi
  local u f
  u="$(api __state-dir/plan | jq -r '.unmarkedBram')"
  f="$(api __state-dir/plan | jq -r '.foreignDotBram')"
  if [ "$u" = "true" ] && [ "$f" = "false" ]; then ok "state-dir plan reports unmarkedBram, not foreignDotBram"; else bad "state-dir plan reports unmarkedBram, not foreignDotBram" "got: $u / $f"; fi
  shutdown_bram
}

scenario_stale_instructions() {
  # #465: a set-up project whose conventions copy no longer matches. The
  # status used to say only claudeNeedsSetup=true; setupReasons must name the
  # failed check, and a missing hook must read differently.
  local dir="$WORK_ROOT/stale_instructions"; mkdir -p "$dir"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  launch "$dir" || return
  run_setup; sleep 1
  assert_field claudeNeedsSetup false
  printf '<!-- bram v0.0.1 -->\nold text\n' > "$dir/.claude/bram-conventions.md"
  sleep 1
  snap stale "Conventions copy staled by hand: the needs-setup banner names stale instructions (#465)."
  assert_field claudeNeedsSetup true
  assert_field claudeDocsCurrent false
  assert_field menuHookRegistered true
  local reasons; reasons="$(api __enhance/status | jq -c '.setupReasons')"
  if [ "$reasons" = '["claude-instructions-stale"]' ]; then
    ok "setupReasons names stale instructions only"
  else
    bad "setupReasons names stale instructions only" "got: $reasons"
  fi
  shutdown_bram
}

scenario_antigravity_reasons() {
  # agy-setup-reasons: with Antigravity active, removing Bram's group from
  # .agents/hooks.json or staling .agents/rules/ must report its own code in
  # setupReasons rather than leaving setupReasons empty.
  local dir="$WORK_ROOT/antigravity_reasons"; mkdir -p "$dir"
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  printf '{"shell":{"agent":"antigravity","startupPolicy":"none"}}\n' > "$dir/.bram.json"
  launch "$dir" || return
  run_setup; sleep 1
  assert_field activeProvider antigravity
  assert_field antigravityNeedsSetup false
  assert_field providerNeedsSetup false
  local reasons; reasons="$(api __enhance/status | jq -c '.setupReasons')"
  if [ "$reasons" = '[]' ]; then
    ok "setupReasons empty when Antigravity setup is current"
  else
    bad "setupReasons empty when Antigravity setup is current" "got: $reasons"
  fi
  jq 'del(.["bram-worklist-guard"])' "$dir/.agents/hooks.json" > "$dir/.agents/hooks.json.tmp" \
    && mv "$dir/.agents/hooks.json.tmp" "$dir/.agents/hooks.json"
  sleep 1
  snap hook-missing "Antigravity active, its guard group removed from .agents/hooks.json: the needs-setup banner names the missing hook (the watcher now covers .agents/)."
  assert_field antigravityNeedsSetup true
  assert_field providerNeedsSetup true
  assert_field antigravityHooks missing
  reasons="$(api __enhance/status | jq -c '.setupReasons')"
  if [ "$reasons" = '["antigravity-hook-missing"]' ]; then
    ok "setupReasons names missing Antigravity hook group"
  else
    bad "setupReasons names missing Antigravity hook group" "got: $reasons"
  fi
  rm -f "$dir/.agents/rules/bram-conventions-1.md"
  sleep 1
  assert_field antigravityRulesCurrent false
  reasons="$(api __enhance/status | jq -c '.setupReasons')"
  if [ "$reasons" = '["antigravity-hook-missing","antigravity-rules-stale"]' ]; then
    ok "setupReasons names missing hook group and stale rules"
  else
    bad "setupReasons names missing hook group and stale rules" "got: $reasons"
  fi
  run_setup; sleep 1
  assert_field antigravityNeedsSetup false
  assert_field providerNeedsSetup false
  shutdown_bram
}

scenario_legacy_hooks() {
  # #173: a project carrying the retired generic hook names.
  local dir="$WORK_ROOT/legacy_hooks"; mkdir -p "$dir/.claude/hooks"
  # issue-448: Setup runs only at a git repo's root.
  git -C "$dir" init -q
  printf '# scratch\n' > "$dir/README.md"
  printf '#!/usr/bin/env python3\n# legacy\n' > "$dir/.claude/hooks/worklist-guard.py"
  printf '#!/usr/bin/env python3\n# legacy\n' > "$dir/.claude/hooks/permission-menu-hook.py"
  launch "$dir" || return
  run_setup; sleep 1
  assert_setup_landed "$dir"
  shutdown_bram
}

scenario_nested() {
  # A managed parent means this launch is nested, which is near-certainly a
  # mistake (lib.rs:33555). Setup is NOT run here -- the point is the warning.
  local parent="$WORK_ROOT/nested_parent"
  local dir="$parent/child"
  mkdir -p "$dir"
  # issue-448: the child must be a project folder (a repo root) for nesting
  # to be the question; a non-repo child is refused before nesting is asked.
  git -C "$dir" init -q
  printf '{}\n' > "$parent/.bram.json"
  printf '# child\n' > "$dir/README.md"
  launch "$dir" || return
  snap nested "A repo nested under a managed parent: the nesting warning; Setup not run."
  local nested; nested="$(status_field nestedUnder)"
  if [ "$nested" != "null" ] && [ -n "$nested" ]; then
    ok "nestedUnder reported ($nested)"
  else
    bad "nestedUnder reported" "got: $nested"
  fi
  # The targeting check: a nested launch must not be auto-set-up.
  assert_trace "$dir" "\[auto-setup\] op=skip reason=nested" "auto-setup skipped on nested launch"
  if [ -e "$(bram_state_dir "$dir")/.worklist-authorization.json" ]; then
    bad "nested launch not seeded" "worklist authorization present"
  else
    ok "nested launch not seeded"
  fi
  shutdown_bram
}

# ---------------------------------------------------------------------------

trap 'shutdown_bram' EXIT INT TERM

require_bin
command -v jq >/dev/null || { echo "jq required"; exit 127; }
printf 'workdir: %s\n' "$WORK_ROOT"

SCENARIOS=(nogit_undecided nogit_freestyle nogit_workflow subfolder pristine_git already_setup stale_instructions antigravity_reasons legacy_hooks nested held_mixed plain_legacy_moves foreign_dot_bram foreign_dot_bram_damaged unmarked_bram)
[ $# -gt 0 ] && SCENARIOS=("$@")

for s in "${SCENARIOS[@]}"; do
  SCENARIO="$s"
  banner "$s"
  if ! declare -f "scenario_$s" > /dev/null; then
    bad "unknown scenario: $s"
    continue
  fi
  # A stale picture from an earlier run must not survive a scenario that
  # takes none this time.
  [ -n "$SHOTS" ] && rm -f "$SHOTS"/[0-9][0-9]-"$s"-*.png
  "scenario_$s"
  shutdown_bram
done

printf '\n=== %d passed, %d failed ===\n' "$PASS" "$FAIL"
write_narrative
if [ "$FAIL" -gt 0 ] && [ "$KEEP_ON_FAIL" = "1" ]; then
  printf 'projects kept for inspection: %s\n' "$WORK_ROOT"
else
  [ "$FAIL" -eq 0 ] && [ -z "${HARNESS_TMP:-}" ] && rm -rf "$WORK_ROOT"
fi
exit "$FAIL"
