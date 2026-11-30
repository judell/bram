#!/usr/bin/env python3
"""Which regions of src-tauri/src/lib.rs change together in commits?

Usage: python3 -I scripts/lib-rs-cochange.py [--since 2026-10-01]
           [--second-since 2026-11-19] [--file PATH]
           [--dump-prefixes] [--dump-other]
       LIBRS_COCHANGE_CACHE=<path> caches parsed commits between runs.
       About 2 minutes uncached. Measured for judell/bram#487.

Prints a Markdown report to stdout. Stdlib only, read-only on the repo.

Method
------
1. `git log -p -U0 --no-merges -- <file>` gives every hunk of every commit.
2. For each commit, the file at its PARENT is scanned into item spans
   (fn / struct / enum / impl / const / static / type / trait / mod / macro),
   with a tokenizer that skips comments, strings, raw strings (r#"..."#),
   byte strings and char literals, so JSON braces in raw strings do not
   confuse depth. Each hunk's old-side line range is mapped onto those spans.
   Pure insertions use the item(s) the added lines define (indent 0, or
   indent 4 inside a mod) when there are any, else the item containing the
   insertion point. (git's own @@ context header is only "nearest fn
   above", wrong for new items, so it is used as a cross-check, not as
   the source.)
3. Items inside `#[cfg(test)] mod X { .. }` (or carrying #[cfg(test)]/#[test])
   are test code and are attributed to the family of the code they test,
   inferred from the mod name (minus `_tests`) and, failing that, the test
   fn's own name.
4. Items are grouped into families by FAMILY_RULES below (derived from the
   name-prefix survey; see --dump-prefixes) and then checked by co-change.
"""
import argparse
import bisect
import collections
import itertools
import os
import re
import subprocess
import sys
import tempfile
import time

T0 = time.time()
REPO = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True,
                      text=True).stdout.strip() or os.getcwd()

# ---------------------------------------------------------------- tokenizer
TOKEN_RE = re.compile(
    r"""
      (?P<lc>//[^\n]*)
    | (?P<bc>/\*.*?\*/)
    | (?P<raw>b?r(?P<h>\#*)".*?"(?P=h))
    | (?P<str>b?"(?:\\.|[^"\\])*")
    | (?P<chr>b?'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])')
    | (?P<ob>\{)
    | (?P<cb>\})
    """, re.X | re.S)

ITEM_RE = re.compile(
    r"^(?P<ind>[ ]*)(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(?:extern\s+\"[^\"]*\"\s+)?(?:const\s+(?=unsafe|async|fn))?"
    r"(?P<kw>fn|struct|enum|union|trait|type|static|const|mod|impl|use|macro_rules!)\b\s*(?P<rest>.*)$")
MACRO_ITEM_RE = re.compile(r"^(?P<ind>[ ]*)(?P<name>[A-Za-z_]\w*)!\s*[\({\[]")


class Item:
    __slots__ = ("name", "kind", "start", "end", "test", "parent", "children", "ind", "ind_depth", "start_line_hdr")

    def __init__(self, name, kind, start, test, parent, ind):
        self.name, self.kind, self.start, self.test = name, kind, start, test
        self.parent, self.children, self.end, self.ind = parent, [], None, ind

    @property
    def full(self):
        return (self.parent.name + "::" if self.parent and self.parent.kind == "mod" else "") + self.name


def item_name(kw, rest):
    if kw == "use":
        return "use"
    if kw == "impl":
        r = re.sub(r"^<[^>]*>\s*", "", rest)
        m = re.search(r"\bfor\s+([A-Za-z_][\w:]*)", r)
        m = m or re.match(r"([A-Za-z_][\w:]*)", r)
        return "impl " + (m.group(1) if m else "?")
    m = re.match(r"([A-Za-z_]\w*)", rest)
    return m.group(1) if m else kw


def scan(text):
    """Return (items top-level list, nlines). Items partition the file."""
    nl = [i for i, c in enumerate(text) if c == "\n"] if False else None
    starts = [0]
    for m in re.finditer("\n", text):
        starts.append(m.end())
    nlines = len(starts)
    delta = [0] * (nlines + 1)
    dead = [False] * (nlines + 1)  # line starts inside a multi-line token
    for m in TOKEN_RE.finditer(text):
        k = m.lastgroup
        if k == "h":
            k = "raw"
        sl = bisect.bisect_right(starts, m.start()) - 1
        if k == "ob":
            delta[sl] += 1
        elif k == "cb":
            delta[sl] -= 1
        elif k in ("bc", "raw", "str"):
            el = bisect.bisect_right(starts, m.end() - 1) - 1
            for l in range(sl + 1, el + 1):
                dead[l] = True
    lines = text.split("\n")
    depth_at = [0] * (nlines + 1)
    d = 0
    for i in range(nlines):
        depth_at[i] = d
        d += delta[i]
    top = []
    stack = []  # open containers: (item)
    pending_attr_start = None
    pending_test = False
    cur_top = None
    i = 0
    items_flat = []
    for i in range(nlines):
        line = lines[i] if i < len(lines) else ""
        if dead[i]:
            continue
        s = line.strip()
        dep = depth_at[i]
        if s.startswith("#[") or s.startswith("#!["):
            if pending_attr_start is None:
                pending_attr_start = i
            if "cfg(test)" in s or s.startswith("#[test]"):
                pending_test = True
            continue
        if s.startswith("///") or s.startswith("//!"):
            if pending_attr_start is None:
                pending_attr_start = i
            continue
        if s == "" or s.startswith("//"):
            continue
        # maintain container: leave a container once depth returns to its depth
        while cur_top is not None and dep <= cur_top.ind_depth and i > cur_top.start_line_hdr:
            cur_top = None
        m = ITEM_RE.match(line)
        mm = None if m else MACRO_ITEM_RE.match(line)
        want = None
        if dep == 0 and (m or mm):
            want = 0
        elif dep == 1 and cur_top is not None and cur_top.kind in ("mod", "impl", "trait") and (m or mm):
            want = 1
        if want is None:
            pending_attr_start, pending_test = None, False
            continue
        if m:
            kw = m.group("kw")
            name = item_name(kw, m.group("rest"))
            kind = kw
        else:
            name, kind = mm.group("name") + "!", "macro"
        start = pending_attr_start if pending_attr_start is not None else i
        test = pending_test
        pending_attr_start, pending_test = None, False
        if want == 0:
            it = Item(name, kind, start, test, None, 0)
            it.ind_depth = 0
            it.start_line_hdr = i
            top.append(it)
            cur_top = it if kind in ("mod", "impl", "trait") else None
            items_flat.append(it)
        else:
            it = Item(name, kind, start, cur_top.test or test, cur_top, 4)
            cur_top.children.append(it)
            items_flat.append(it)
    # ends: contiguous partition
    for a, b in zip(top, top[1:] + [None]):
        a.end = (b.start - 1) if b else nlines - 1
    for t in top:
        ch = t.children
        for a, b in zip(ch, ch[1:] + [None]):
            a.end = (b.start - 1) if b else t.end
    # blank/comment tail between a container's last child and the next top item
    # stays with the last child; acceptable (documented limit).
    return top, nlines


def leaf_items(top):
    out = []
    for t in top:
        if t.children and t.kind == "mod":
            # the mod header itself (before first child) counts as the mod
            out.append((t.start, t.children[0].start - 1, t, t.test))
            for c in t.children:
                out.append((c.start, c.end, c, c.test))
        else:
            out.append((t.start, t.end, t, t.test))
    return out


class Spans:
    def __init__(self, text):
        top, n = scan(text)
        self.top, self.n = top, n
        self.leaves = leaf_items(top)
        self.starts = [l[0] for l in self.leaves]

    def at(self, line0):
        i = bisect.bisect_right(self.starts, line0) - 1
        if i < 0:
            return None
        s, e, it, t = self.leaves[i]
        return it if line0 <= e else None

    def top_at(self, line0):
        for t in self.top:
            if t.start <= line0 <= t.end:
                return t
        return None


# ---------------------------------------------------------------- families
# (regex on the item's bare name, family). Ordered; first match wins.
# Test items are classified via classify_test().
FAMILY_RULES = []  # filled by build_rules() below


def build_rules():
    """Ordered substring rules on the lower-cased item name (first match wins)."""
    R = [
        ("subagent_spine", r"subagent|^st_|parent_?scan|background_status|spine"),
        ("delegated", r"delegated"),
        ("opencode_antigravity", r"antigravity|opencode"),
        ("codex", r"codex"),
        ("enhance", r"enhance"),
        ("send_ledger", r"send_ledger|outbound_send|sendledger"),
        ("tool_call_describe", r"tool_call|describe|compaction"),
        ("worklist_commit", r"diff|patch|shared_files|untracked|staged|pending_closes|attach_pending|clear_proposing|membership|^interval_|reanchor|landed|precheck|worklist_commit|commit_refusal|commit_gate|hunk|apply_and_commit|handle_commit|gate_raw|gate_merge|gate_"),
        ("worklist", r"worklist"),
        ("hook_guard", r"guard|hook|fence|secret|permission|audit|deny|redact|signature|loopback_gate"),
        ("story_log", r"story|narrat|log_tab"),
        ("search", r"search"),
        ("worklist", r"claim|grant|plan_|_plan|inflight|feedback|sentinel|authoriz|iterate|draft|approv|resolve|mutate|prune|coordination|joint|needs_you|misaddressed|handoff"),
        ("issue_close", r"issue|forge|queued_close|gh_|glab"),
        ("git", r"^git|_git|push|branch|worktree|scenario|rebase|stash|remote|commit|repo"),
        ("agent_launch", r"switch_agent|launch|start_agent|begin_agent|reload_agent|login_switch|create_new_session|fresh|agent_provider|agent_cli|autostart|catch_up|^agent|agent_status"),
        ("pty_terminal", r"term_modal|shell_marker|shell_prompt|boot_evidence|strip_ansi|deferral|esc_|single_esc|pty|terminal|grid|reveal|composer|prompt_shape|pane_|nudge|screen|attention|menu|redraw|access_skip|submit"),
        ("session", r"session|transcript|turn|resume|provider|pair|conversation|claude|jsonl|digest|latest_"),
        ("tokens_context", r"token|usage|cost|context"),
        ("state_dir", r"state_dir|state_migrate|state_hold|migrate|settings_note|self_ignore|bram_owned|fold_untracked|state"),
        ("setup_status", r"setup|status|seed|startup|agents_md|conventions|doctor|check_|greeting|install"),
        ("settings_ui", r"settings|project|config|^ui|dock|window|voice|whisper|screenshot|tray|shortcut|ui_|origin"),
        ("tasks_alerts", r"task|alert|notice|reminder|toast"),
        ("shell_runtime", r"self_update|self_probe|proxy|mime|shutdown|parse_cli|fetch_app|machine|preview_shim|iso_to_ms|byte_range|run_index|probestats|companion|stage_manager|hidden"),
        ("events_http", r"watch|emit|trace|route|http|serve|scheme|uri_|event|respond|request|cors|bram_port|^read|^write|^handle"),
    ]
    return [(f, re.compile(p)) for f, p in R]


FAMILY_RULES = build_rules()
HUB_NAMES = {"run", "main", "use", "AppState", "handle_request", "route", "dispatch"}


def classify_name(name):
    base = name.split("::")[-1]
    base = re.sub(r"^impl ", "", base)
    base = base.lower()
    for f, rx in FAMILY_RULES:
        if rx.search(base):
            return f
    return None


def classify_test(modname, fname):
    for cand in (re.sub(r"_?tests?$", "", modname), fname, re.sub(r"^(test_|tests_)", "", fname)):
        f = classify_name(cand) if cand else None
        if f:
            return f
    # last resort: words of the test name
    for w in re.split(r"_", fname):
        f = classify_name(w + "_x")
        if f:
            return f
    return None


def family_of_raw(raw):
    name, kind, test, parent = raw
    p = Item(parent, "mod", 0, test, None, 0) if parent else None
    return family_of(Item(name, kind, 0, test, p, 4 if p else 0))


def family_of(item):
    """item: Item. Returns family string."""
    if item.kind == "use" or item.name == "use":
        return "(ignored:use)"
    if item.kind == "mod" and not item.children and not item.test and item.name != "":
        # `mod x;` declarations (module registration) are ignorable
        pass
    if item.test:
        top = item
        while top.parent:
            top = top.parent
        if item.parent is not None:
            f = classify_test(item.parent.name, item.name)
        else:
            f = classify_test(item.name, item.name)
        return (f or "other") + "+test"
    f = classify_name(item.name)
    return f or "other"


# ---------------------------------------------------------------- git
def git(*args, check=True):
    r = subprocess.run(["git", "-C", REPO, *args], capture_output=True, text=True, errors="replace")
    return r.stdout


HUNK_RE = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$")
DEF_RE = re.compile(
    r"^(?P<ind> *)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+(?=unsafe|async|fn))?"
    r"(?P<kw>fn|struct|enum|trait|type|static|const|mod|impl)\b\s*(?P<rest>.*)$")


def parse_log(since, path, attrs):
    out = git("-c", f"core.attributesFile={attrs}", "log", "-p", "-U0", "--no-merges",
              "--format=@@@COMMIT %H %ad %s", "--date=short", f"--since={since}", "--", path)
    commits = []
    cur = None
    for ln in out.split("\n"):
        if ln.startswith("@@@COMMIT "):
            _, h, d, *s = ln.split(" ", 3)
            cur = {"hash": h, "date": d, "subject": s[0] if s else "", "hunks": []}
            commits.append(cur)
            continue
        if cur is None:
            continue
        m = HUNK_RE.match(ln)
        if m:
            a, b, c, d2, ctx = m.groups()
            cur["hunks"].append({"os": int(a), "ol": 1 if b is None else int(b),
                                 "ns": int(c), "nl": 1 if d2 is None else int(d2),
                                 "ctx": ctx, "add": [], "rem": 0})
        elif cur["hunks"]:
            h = cur["hunks"][-1]
            if ln.startswith("+") and not ln.startswith("+++"):
                h["add"].append(ln[1:])
            elif ln.startswith("-") and not ln.startswith("---"):
                h["rem"] += 1
    return commits


def hunk_items(sp, h):
    """Return list of (Item, weight-lines)."""
    os_, ol, nl = h["os"], h["ol"], h["nl"]
    total = ol + nl
    res = []
    if ol > 0:
        lo, hi = os_ - 1, os_ - 1 + ol - 1  # 0-based inclusive
        cnt = collections.Counter()
        for l in range(lo, hi + 1) if ol < 4000 else range(lo, hi + 1, max(1, ol // 2000)):
            it = sp.at(l)
            if it is not None:
                cnt[it] += 1
        # items fully inside added-definition set
        if not cnt:
            it = sp.at(lo)
            if it:
                cnt[it] = 1
        s = sum(cnt.values())
        for it, c in cnt.items():
            res.append((it, total * c / s))
        return res
    # pure insertion after old line os_ (1-based) => 0-based index os_-1
    defs = []
    cont = sp.top_at(max(os_ - 1, 0))
    for a in h["add"]:
        m = DEF_RE.match(a)
        if not m:
            continue
        ind = len(m.group("ind"))
        kw = m.group("kw")
        name = item_name(kw, m.group("rest"))
        if ind == 0:
            defs.append((name, kw, None))
        elif ind == 4 and cont is not None and cont.kind == "mod":
            defs.append((name, kw, cont))
    if defs:
        w = total / len(defs)
        for name, kw, cont_ in defs:
            it = Item(name, kw, 0, bool(cont_ and cont_.test), cont_, 4 if cont_ else 0)
            if cont_ is None and h["add"]:
                # a top-level def: test-ness from attribute on a preceding added line
                idx = [i for i, a in enumerate(h["add"]) if DEF_RE.match(a) and item_name(DEF_RE.match(a).group("kw"), DEF_RE.match(a).group("rest")) == name]
                if idx and any("cfg(test)" in x or x.strip().startswith("#[test]") for x in h["add"][max(0, idx[0] - 3):idx[0]]):
                    it.test = True
            res.append((it, w))
        return res
    it = sp.at(max(os_ - 1, 0))
    if it:
        res.append((it, total))
    return res


# ---------------------------------------------------------------- analysis
def analyse(commits, path):
    """Returns per-commit dict: {item_full: (family, is_test, lines)} ."""
    by_commit = []
    # order: git log is newest-first; parents are fetched individually.
    for c in commits:
        txt = git("show", f"{c['hash']}^:{path}")
        sp = Spans(txt)
        items = collections.defaultdict(lambda: [None, False, 0.0])
        for h in c["hunks"]:
            for it, w in hunk_items(sp, h):
                full = it.full
                rec = items[full]
                rec[0] = (it.name, it.kind, it.test, it.parent.name if it.parent else None)
                rec[1] = it.test
                rec[2] += w
        c["items"] = {k: tuple(v) for k, v in items.items()}
        by_commit.append(c)
    return by_commit


def head_sizes(path):
    txt = open(os.path.join(REPO, path), encoding="utf-8", errors="replace").read()
    sp = Spans(txt)
    fam = collections.defaultdict(lambda: [0, 0])  # code, test
    items = {}
    for s, e, it, t in sp.leaves:
        f = family_of(it)
        base = f.replace("+test", "")
        n = e - s + 1
        fam[base][1 if it.test else 0] += n
        items[it.full] = (f, n)
    return fam, items, sp.n


IGNORE_FAMILIES = {"(ignored:use)"}
IGNORE_ITEMS = {"run", "main", "use", "handle_http", "mod search_index", "mod worklist_state", "mod token_accounting",
                "mod context_stack", "mod grant_lifecycle"}


def strip_test(f):
    return f.replace("+test", "")


def report(commits, window_name, hsz, out):
    fam_commits = collections.defaultdict(set)
    fam_lines = collections.Counter()
    fam_testlines = collections.Counter()
    item_commits = collections.defaultdict(set)
    item_fam = {}
    all_item_commits = collections.defaultdict(set)
    all_item_fam = {}
    total_lines = test_lines = 0.0
    ignored_counter = collections.Counter()
    per_commit_fams = {}
    for c in commits:
        fams = set()
        for name, (f, ist, w) in c["items"].items():
            total_lines += w
            if ist:
                test_lines += w
            bare = name.split("::")[-1]
            all_item_commits[name].add(c["hash"])
            all_item_fam[name] = strip_test(f)
            if f in IGNORE_FAMILIES or name in IGNORE_ITEMS or bare in IGNORE_ITEMS:
                ignored_counter[name] += 1
                continue
            b = strip_test(f)
            fams.add(b)
            fam_commits[b].add(c["hash"])
            fam_lines[b] += w
            if ist:
                fam_testlines[b] += w
            item_commits[name].add(c["hash"])
            item_fam[name] = b
        per_commit_fams[c["hash"]] = fams
    n = len(commits)
    P = out.append
    P(f"## Window: {window_name}")
    P("")
    P(f"- Commits touching lib.rs: **{n}**; changed lines (added+removed, apportioned): **{total_lines:,.0f}**; "
      f"test lines: **{test_lines:,.0f} ({100*test_lines/max(total_lines,1):.0f}%)**")
    multi = sum(1 for v in per_commit_fams.values() if len(v) > 1)
    P(f"- Commits touching more than one family (after ignoring {', '.join(sorted(IGNORE_ITEMS))} and `use` lines): "
      f"**{multi}/{n}**; mean families per commit "
      f"{sum(len(v) for v in per_commit_fams.values())/max(n,1):.2f}")
    P(f"- Ignored cross-cutting item edits: {sum(ignored_counter.values())} "
      f"(top: {', '.join(f'{k} x{v}' for k, v in ignored_counter.most_common(6))})")
    P("")
    # pair co-change
    pair = collections.Counter()
    for fams in per_commit_fams.values():
        for a, b in itertools.permutations(sorted(fams), 2):
            pair[(a, b)] += 1
    rows = []
    for f in fam_commits:
        cs = fam_commits[f]
        solo = sum(1 for h in cs if len(per_commit_fams[h]) == 1)
        partners = sorted(((pair[(f, g)], g) for g in fam_commits if g != f and pair[(f, g)]), reverse=True)[:3]
        code, test = hsz.get(f, [0, 0])
        rows.append((f, len(cs), fam_lines[f], 100 * fam_testlines[f] / max(fam_lines[f], 1), solo / len(cs),
                     code, test, partners))
    rows.sort(key=lambda r: -r[1])
    P("| family | commits | chg lines | test% of chg | solo rate | HEAD code lines | HEAD test lines | top 3 co-change partners |")
    P("|---|---:|---:|---:|---:|---:|---:|---|")
    for f, nc, ln, tp, sr, code, test, partners in rows:
        pr = ", ".join(f"{g} ({k})" for k, g in partners)
        P(f"| {f} | {nc} | {ln:,.0f} | {tp:.0f}% | {100*sr:.0f}% | {code:,} | {test:,} | {pr} |")
    P("")
    # ranking
    P("### Ranked carve-out candidates (commits x solo rate; HEAD size as tiebreak, smaller first)")
    P("")
    P("| rank | family | commits | solo rate | score = commits x solo | HEAD lines (code+test) |")
    P("|---:|---|---:|---:|---:|---:|")
    rk = sorted([r for r in rows if r[0] != "other"], key=lambda r: (-(r[1] * r[4]), r[5] + r[6]))
    for i, r in enumerate(rk[:8], 1):
        P(f"| {i} | {r[0]} | {r[1]} | {100*r[4]:.0f}% | {r[1]*r[4]:.1f} | {r[5]+r[6]:,} |")
    P("")
    # hubs
    P("### Cross-cutting hubs (items touched by many commits; fams = families of the OTHER items in those commits)")
    P("")
    P("| item (ignored* = excluded from solo-rate) | family | commits | distinct other families co-touched | top co-touched families |")
    P("|---|---|---:|---:|---|")
    hubs = sorted(all_item_commits.items(), key=lambda kv: -len(kv[1]))[:14]
    for name, cs in hubs:
        co = collections.Counter()
        for h in cs:
            for g in per_commit_fams[h]:
                if g != all_item_fam[name]:
                    co[g] += 1
        ig = "*" if (name in IGNORE_ITEMS or name.split("::")[-1] in IGNORE_ITEMS or all_item_fam[name] == "(ignored:use)") else ""
        P(f"| {name}{' ignored*' if ig else ''} | {all_item_fam[name]} | {len(cs)} | {len(co)} | "
          + ", ".join(f"{g} ({k})" for g, k in co.most_common(3)) + " |")
    P("")
    # pair matrix top
    P("### Strongest family pairs (commits touching both)")
    P("")
    seen = set()
    pr = []
    for (a, b), k in pair.most_common():
        if (b, a) in seen:
            continue
        seen.add((a, b))
        pr.append((a, b, k))
    P("| pair | commits both | % of smaller family's commits |")
    P("|---|---:|---:|")
    for a, b, k in pr[:10]:
        sm = min(len(fam_commits[a]), len(fam_commits[b]))
        P(f"| {a} + {b} | {k} | {100*k/sm:.0f}% |")
    P("")
    return item_commits


def file_commit_count(path, since):
    out = git("log", "--no-merges", "--format=%H", f"--since={since}", "--", path)
    return len([l for l in out.split("\n") if l])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--since", default="2026-10-01")
    ap.add_argument("--second-since", default="2026-11-19")
    ap.add_argument("--file", default="src-tauri/src/lib.rs")
    ap.add_argument("--dump-prefixes", action="store_true")
    ap.add_argument("--dump-other", action="store_true")
    a = ap.parse_args()
    tmp = tempfile.NamedTemporaryFile("w", suffix=".attr", delete=False)
    tmp.write("*.rs diff=rust\n")
    tmp.close()
    try:
        import pickle
        cp = os.environ.get("LIBRS_COCHANGE_CACHE")
        if cp and os.path.exists(cp):
            commits = pickle.load(open(cp, "rb"))
        else:
            commits = parse_log(a.since, a.file, tmp.name)
            analyse(commits, a.file)
            if cp:
                pickle.dump(commits, open(cp, "wb"))
        for c in commits:
            c["items"] = {k: (family_of_raw(v[0]), v[1], v[2]) for k, v in c["items"].items()}
    finally:
        os.unlink(tmp.name)
    hsz, hitems, hn = head_sizes(a.file)
    if a.dump_prefixes:
        c = collections.Counter()
        for cm in commits:
            for name, (f, t, w) in cm["items"].items():
                c[(f, name.split("::")[-1].split("_")[0])] += 1
        for k, v in c.most_common(120):
            print(v, k)
        return
    if a.dump_other:
        c = collections.Counter()
        for cm in commits:
            for name, (f, t, w) in cm["items"].items():
                if f.startswith("other"):
                    c[name] += 1
        for k, v in c.most_common(150):
            print(v, k)
        return
    out = []
    P = out.append
    P(f"# lib.rs co-change report")
    P("")
    P(f"File `{a.file}` at HEAD: {hn:,} lines. Window since {a.since}.")
    P("")
    report(commits, f"since {a.since}", {k: v for k, v in hsz.items()}, out)
    late = [c for c in commits if c["date"] >= a.second_since]
    report(late, f"{a.second_since}..HEAD", {k: v for k, v in hsz.items()}, out)
    # context
    P("## Other hot shared files (commits in the same window, context only)")
    P("")
    for p in ("app/__shell/helpers.js", "docs/trace-vocabulary.md", a.file):
        P(f"- `{p}`: {file_commit_count(p, a.since)} commits since {a.since}; "
          f"{file_commit_count(p, a.second_since)} since {a.second_since}")
    P("")
    # accuracy cross-check: git's own header vs. our attribution
    agree = tot = 0
    for c in commits:
        names = {n.split("::")[-1].replace("impl ", "") for n in c["items"]}
        for h in c["hunks"]:
            m = re.search(r"(?:fn|struct|enum|impl|mod|trait|const|static|type)\s+(?:<[^>]*>\s*)?(\w+)", h["ctx"])
            if h["ol"] > 0 and m:
                tot += 1
                if m.group(1) in names or any(m.group(1) in n for n in c["items"]):
                    agree += 1
    P("## Method check")
    P("")
    P(f"- Modification hunks whose git `@@` header function appears among our attributed items for that commit: {agree}/{tot} ({100*agree/max(tot,1):.0f}%).")
    P(f"- Runtime: {time.time()-T0:.0f}s.")
    print("\n".join(out))


if __name__ == "__main__":
    main()
