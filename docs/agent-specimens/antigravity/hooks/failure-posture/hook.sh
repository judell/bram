#!/bin/bash
# hook.sh <case> <workspace>: record the payload, then misbehave as asked.
# The real-stalled cases need BRAM_GUARD_BIN, a built bram-guard.
payload=$(cat)
printf '%s\n' "$payload" >> "$2.payloads.jsonl"
case "$1" in
  allow) printf '{"decision":"allow"}\n' ;;
  deny) printf '{"decision":"deny","reason":"specimen deny"}\n' ;;
  exit1|wrapper-crash) exit 1 ;;
  exit2) echo boom >&2; exit 2 ;;
  badjson) printf 'not json\n' ;;
  empty) ;;
  hang|wrapper-hang) exec sleep 8 ;;
  # The real guard whose stdin never closes (a fifo nobody writes): only its own deadline answers.
  real-stalled|wrapper-real-stalled) f=$(mktemp -u); mkfifo "$f"; exec 3<>"$f"; rm -f "$f"
    "$BRAM_GUARD_BIN" guard antigravity-worklist <&3 ;;
esac
