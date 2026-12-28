# Archived scripts

These are one-investigation probes and censuses, kept for the record. Each ran against the trace layouts and state folder of its time (`resources/` before 0.8.4, `.bram/` after) and may not run unchanged today; some compute their repo root from their old location (`scripts/..`) and would need a path fix. The live instruments are listed in the reference pointer list of `docs/developing-bram.md`.

Twelve finished probes that used to be here were deleted in December 2026. `c20c4fc3` is the last commit that has them: `git show c20c4fc3:scripts/archive/README.md` lists what each one measured.

Dates are when the script was added (`git log --diff-filter=A`); issues come from the script's own header.

| Name | What it measured or probed | Served | Live replacement |
|---|---|---|---|
| `smoke-hook-write-trace.sh` | Smoke test that the guard writes its trace line | 2026-06-13, guard tracing | none |
| `right-pane-reload-probe.sh` | Unattended repro and regression guard for the preview pane reloading on any file change | 2026-09-21, #385 | none |
| `send-switch-report.py` | Summarized what follows a pane send, from traces | 2026-09-24, Transcript auto-switch policy | the Log tab |
| `xmlui-nav-repro/` | Fixture checking a `DataSource` with a nested payload does not pin the router; run after each XMLUI revendor | 2026-09-09, #371, xmlui 0.14.27 revendor | none |
