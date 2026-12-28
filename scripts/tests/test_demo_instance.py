from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import time
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "demo_instance.py"
SPEC = importlib.util.spec_from_file_location("demo_instance", SCRIPT)
assert SPEC and SPEC.loader
demo = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(demo)


def git(repo: Path, *args: str) -> str:
    return subprocess.run(
        ["git", "-C", str(repo), *args],
        check=True,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    ).stdout.strip()


def worktree_snapshot(repo: Path) -> dict[str, bytes]:
    # .bram/.migrated-from carries the hydrate's time, so it differs by design.
    return {
        str(path.relative_to(repo)): path.read_bytes()
        for path in sorted(repo.rglob("*"))
        if path.is_file()
        and ".git" not in path.relative_to(repo).parts
        and path.relative_to(repo).as_posix() != ".bram/.migrated-from"
    }


def claim_refs(repo: Path) -> list[str]:
    return git(
        repo, "for-each-ref", "--format=%(refname) %(objectname)", "refs/bram/claims"
    ).splitlines()


class DemoInstanceTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="bram-demo-test-")
        self.repo = Path(self.temp.name) / "fixture"

    def tearDown(self) -> None:
        self.temp.cleanup()

    def new(self, name: str = "full", starters: list[str] | None = None) -> None:
        demo.new_scenario(
            self.repo,
            name,
            starters or ["disjoint-entanglement", "dependency"],
        )

    def test_new_hydrates_pending_work_and_real_claim_refs(self) -> None:
        self.new()
        base = git(self.repo, "rev-parse", "refs/heads/demo/base")
        boundary = json.loads((self.repo / demo.SCENARIO_META).read_text())["boundary"]
        self.assertEqual(git(self.repo, "rev-parse", "HEAD"), boundary)
        self.assertEqual(git(self.repo, "merge-base", "--is-ancestor", base, boundary), "")
        self.assertNotEqual(git(self.repo, "rev-parse", "scenario/full"), boundary)
        self.assertTrue(git(self.repo, "status", "--short"))
        self.assertEqual(git(self.repo, "ls-files", demo.SCENARIO_META), "")

        claims = json.loads(demo.state_path(self.repo, demo.CLAIMS).read_text())["intervals"]
        self.assertGreaterEqual(len(claims), 6)
        self.assertEqual(
            claim_refs(self.repo),
            [f"{record['ref']} {record['tree']}" for record in claims],
        )
        for record in claims:
            self.assertEqual(git(self.repo, "cat-file", "-t", record["tree"]), "tree")

    def test_starters_measure_safe_and_dependency_sensitive_commit_orders(self) -> None:
        self.new()
        claims = json.loads(demo.state_path(self.repo, demo.CLAIMS).read_text())["intervals"]

        # Byte-exact on purpose: routing the diff through text mode and
        # write_text() lets platform newline translation rewrite the patch
        # (CRLF on Windows), and git apply then correctly refuses context
        # lines that no longer match the LF blobs. The bytes git diff
        # produced are the bytes git apply must check.
        def patch_for(item_id: str, path: str) -> bytes:
            patches = []
            for index, record in enumerate(claims[:-1]):
                if record["ids"] == [item_id]:
                    patches.append(
                        subprocess.run(
                            [
                                "git",
                                "-C",
                                str(self.repo),
                                "diff",
                                record["ref"],
                                claims[index + 1]["ref"],
                                "--",
                                path,
                            ],
                            check=True,
                            stdout=subprocess.PIPE,
                        ).stdout
                    )
            return b"".join(patches)

        def apply_check(candidate: bytes, bases: list[bytes] | None = None) -> bool:
            index_path = Path(self.temp.name) / f"index-{time.time_ns()}"
            patch_path = Path(self.temp.name) / f"patch-{time.time_ns()}"
            env = os.environ.copy()
            env["GIT_INDEX_FILE"] = str(index_path)
            subprocess.run(
                ["git", "-C", str(self.repo), "read-tree", "HEAD"],
                env=env,
                check=True,
            )
            for base_patch in bases or []:
                patch_path.write_bytes(base_patch)
                subprocess.run(
                    ["git", "-C", str(self.repo), "apply", "--cached", str(patch_path)],
                    env=env,
                    check=True,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                )
            patch_path.write_bytes(candidate)
            checked = subprocess.run(
                ["git", "-C", str(self.repo), "apply", "--cached", "--check", str(patch_path)],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
            index_path.unlink(missing_ok=True)
            patch_path.unlink(missing_ok=True)
            return checked.returncode == 0

        top = patch_for("disjoint-entanglement-top", "demo/disjoint-entanglement.txt")
        bottom = patch_for("disjoint-entanglement-bottom", "demo/disjoint-entanglement.txt")
        prepare = patch_for("dependency-prepare", "demo/dependency.txt")
        consume = patch_for("dependency-consume", "demo/dependency.txt")
        self.assertTrue(apply_check(top))
        self.assertTrue(apply_check(bottom))
        self.assertTrue(apply_check(prepare))
        self.assertFalse(apply_check(consume))
        self.assertTrue(apply_check(consume, [prepare]))

    def test_every_starter_hydrates(self) -> None:
        self.new("all", list(demo.STARTERS))
        board = json.loads(demo.state_path(self.repo, demo.WORKLIST).read_text())["items"]
        for starter in demo.STARTERS:
            self.assertTrue(
                any(item["id"].startswith(starter) for item in board), starter
            )

    def test_unmarked_bram_starter_hydrates_an_unmarked_dot_bram(self) -> None:
        # #522: the board in `.bram/`, no marker, no resources/.
        for layout in (demo.LAYOUT_NEW, demo.LAYOUT_LEGACY):
            self.new("unmarked", ["unmarked-bram"])
            demo.use_scenario(self.repo, "unmarked", layout)
            dot = self.repo / ".bram"
            self.assertFalse((self.repo / "resources").exists())
            self.assertFalse((dot / ".gitignore").exists())
            self.assertFalse((dot / ".migrated-from").exists())
            board = json.loads((dot / "worklist.json").read_text())["items"]
            self.assertEqual([i["status"] for i in board], ["proposed"])
            self.assertTrue((dot / "worklist-drafts" / f"{board[0]['id']}.md").is_file())
            self.assertTrue(demo.bram_state.is_unmarked_bram_dir(self.repo))
            self.temp.cleanup()
            self.setUp()

    def test_new_file_left_out_has_untracked_file_and_shared_neighbour(self) -> None:
        self.new("left-out", ["new-file-left-out"])
        new = "demo/new-file-left-out-new.txt"
        shared = "demo/new-file-left-out-shared.txt"
        self.assertTrue((self.repo / new).is_file())
        self.assertEqual(git(self.repo, "ls-files", "--", new), "")
        self.assertIn(
            new, git(self.repo, "ls-files", "--others", "--exclude-standard").splitlines()
        )
        # The shared file is tracked at HEAD and differs from it on disk.
        self.assertEqual(git(self.repo, "ls-files", "--", shared), shared)
        self.assertIn(shared, git(self.repo, "diff", "--name-only").splitlines())
        # Two separable hunks: one per item.
        diff = git(self.repo, "diff", "--unified=0", "--", shared)
        self.assertEqual(diff.count("\n@@ "), 2)

        items = {
            item["id"]: item
            for item in json.loads(demo.state_path(self.repo, demo.WORKLIST).read_text())["items"]
        }
        self.assertEqual(
            set(items), {"new-file-left-out-author", "new-file-left-out-neighbour"}
        )
        self.assertTrue(all(item["status"] == "applied" for item in items.values()))
        self.assertEqual(items["new-file-left-out-author"]["files"], [new, shared])
        # The neighbour edited the shared file without declaring it: a declared
        # overlap would be refused at Start (#504), and this fixture exists to
        # reach the undeclared case, where the lines are unowned.
        own = "demo/new-file-left-out-own.txt"
        self.assertEqual(items["new-file-left-out-neighbour"]["files"], [own])
        self.assertEqual(git(self.repo, "ls-files", "--", own), own)
        self.assertNotIn(own, git(self.repo, "diff", "--name-only").splitlines())
        claims = json.loads(demo.state_path(self.repo, demo.CLAIMS).read_text())["intervals"]
        windows = [record["ids"] for record in claims]
        self.assertEqual(windows.count(["new-file-left-out-author"]), 2)
        self.assertEqual(windows.count(["new-file-left-out-neighbour"]), 1)

    def test_chat_edit_in_item_file_has_item_and_chat_lines_side_by_side(self) -> None:
        self.new("chat-edit", ["chat-edit-in-item-file"])
        path = "demo/chat-edit-in-item-file-file.txt"
        self.assertEqual(git(self.repo, "ls-files", "--", path), path)
        self.assertIn(path, git(self.repo, "diff", "--name-only").splitlines())
        items = json.loads(demo.state_path(self.repo, demo.WORKLIST).read_text())["items"]
        self.assertEqual([item["id"] for item in items], ["chat-edit-in-item-file-author"])
        claims = json.loads(demo.state_path(self.repo, demo.CLAIMS).read_text())["intervals"]
        author = ["chat-edit-in-item-file-author"]
        self.assertEqual([record["ids"] for record in claims], [author, [], author, []])
        trees = [record["tree"] for record in claims]
        # First author window, the unclaimed chat turn, second author window.
        for before, after in zip(trees, trees[1:]):
            self.assertTrue(
                git(self.repo, "diff", "--numstat", before, after, "--", path), (before, after)
            )

    def test_reset_is_byte_and_ref_exact(self) -> None:
        self.new()
        (self.repo / ".bram/.bram-port").write_text("55123\n")
        (self.repo / ".bram/.bram-port.json").write_text('{"port":55123}\n')
        trace = self.repo / ".bram/bram-traces/bram-trace.log"
        trace.parent.mkdir(parents=True)
        trace.write_text("live trace\n")
        before_files = worktree_snapshot(self.repo)
        before_refs = claim_refs(self.repo)
        (self.repo / "demo/disjoint-entanglement.txt").write_text("damaged\n")
        demo.state_path(self.repo, demo.WORKLIST).write_text('{"items":[]}\n')
        git(self.repo, "update-ref", "refs/bram/claims/999", "HEAD^{tree}")
        (self.repo / "stray.tmp").write_text("remove me\n")

        self.assertEqual(demo.reset_scenario(self.repo), "full")
        self.assertEqual(worktree_snapshot(self.repo), before_files)
        self.assertEqual(claim_refs(self.repo), before_refs)
        self.assertFalse((self.repo / "stray.tmp").exists())
        self.assertEqual(trace.read_text(), "live trace\n")

    def test_hydrates_into_dot_bram_as_the_mover_lays_it_out(self) -> None:
        self.new()
        state = self.repo / ".bram"
        self.assertEqual(demo.live_state_dir(self.repo).name, ".bram")
        self.assertFalse((self.repo / "resources").exists())
        self.assertEqual((state / ".gitignore").read_bytes(), b"*\n")
        marker = (state / ".migrated-from").read_text()
        self.assertTrue(marker.startswith(f"{self.repo.resolve() / 'resources'} "), marker)
        self.assertTrue(marker.rstrip().endswith(" demo-hydrate"), marker)
        for rel in (demo.WORKLIST, demo.CLAIMS, demo.DRAFTS):
            self.assertTrue((state / rel).exists(), rel)
        # Nothing under .bram/ is stageable, and the scenario branch keeps
        # its resources/ layout.
        self.assertNotIn(".bram", git(self.repo, "status", "--short", "--untracked-files=all"))
        listed = git(self.repo, "ls-tree", "-r", "--name-only", "scenario/full").splitlines()
        self.assertIn("resources/worklist.json", listed)
        self.assertFalse(any(path.startswith(".bram/") for path in listed))
        self.assertEqual(
            json.loads((demo._runtime_root(self.repo) / "active.json").read_text())["layout"],
            demo.LAYOUT_NEW,
        )

    def test_reset_keeps_live_port_and_traces_from_either_folder(self) -> None:
        self.new()
        # A live instance still on resources/ (it started before the hydrate)
        # has its port and trace carried into .bram/.
        legacy = self.repo / "resources"
        (legacy / "bram-traces").mkdir(parents=True)
        (legacy / ".bram-port").write_text("55123\n")
        (legacy / "bram-traces/bram-trace.log").write_text("legacy trace\n")
        # The board in .bram/ goes stale; reset must rewrite it.
        demo.state_path(self.repo, demo.WORKLIST).write_text('{"items":[]}\n')
        demo.reset_scenario(self.repo)
        state = self.repo / ".bram"
        self.assertFalse(legacy.exists())
        self.assertEqual((state / ".bram-port").read_text(), "55123\n")
        self.assertEqual((state / "bram-traces/bram-trace.log").read_text(), "legacy trace\n")
        self.assertTrue(json.loads((state / demo.WORKLIST).read_text())["items"])

    def test_reset_keeps_every_agents_setup_files(self) -> None:
        self.new()
        setup = (
            ".claude/settings.local.json",
            ".opencode/plugins/bram.js",
            ".opencode/opencode.json",
            ".agents/hooks.json",
            ".agents/rules/bram-conventions-1.md",
            "AGENTS.md",
            "CLAUDE.md",
        )
        for rel in setup:
            path = self.repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("setup\n")
        demo.reset_scenario(self.repo)
        self.assertEqual([rel for rel in setup if not (self.repo / rel).is_file()], [])

    def test_legacy_layout_hydrates_resources_and_reset_repeats_it(self) -> None:
        demo.new_scenario(
            self.repo, "old", ["dependency"], layout=demo.LAYOUT_LEGACY
        )
        self.assertFalse((self.repo / ".bram").exists())
        self.assertEqual(demo.live_state_dir(self.repo).name, "resources")
        self.assertTrue((self.repo / "resources" / demo.WORKLIST).is_file())
        trace = self.repo / "resources/bram-traces/bram-trace.log"
        trace.parent.mkdir(parents=True)
        trace.write_text("live trace\n")

        demo.reset_scenario(self.repo)
        self.assertFalse((self.repo / ".bram").exists())
        self.assertTrue((self.repo / "resources" / demo.WORKLIST).is_file())
        self.assertEqual(trace.read_text(), "live trace\n")

        # An explicit layout overrides the remembered one, live files included.
        demo.use_scenario(self.repo, "old")
        self.assertFalse((self.repo / "resources").exists())
        self.assertEqual((self.repo / ".bram/bram-traces/bram-trace.log").read_text(), "live trace\n")
        demo.reset_scenario(self.repo, demo.LAYOUT_LEGACY)
        self.assertFalse((self.repo / ".bram").exists())
        self.assertEqual(trace.read_text(), "live trace\n")

    def test_capture_stores_the_same_tree_from_either_layout(self) -> None:
        self.new("start", ["dependency", "expired-authorization"])
        extra = demo.state_path(self.repo, "feedback-drafts/1-dependency-prepare.md")
        extra.parent.mkdir(parents=True)
        extra.write_text("user feedback\n")

        def tree(name: str) -> list[str]:
            # Every entry but the metadata, which names its own scenario.
            return [
                line
                for line in git(self.repo, "ls-tree", "-r", f"scenario/{name}").splitlines()
                if not line.endswith("\t" + demo.SCENARIO_META)
            ]

        demo.capture_scenario(self.repo, "from-new")
        self.assertEqual(demo.live_state_dir(self.repo).name, ".bram")
        demo.use_scenario(self.repo, "from-new", demo.LAYOUT_LEGACY)
        demo.capture_scenario(self.repo, "from-legacy")
        self.assertEqual(demo.live_state_dir(self.repo).name, "resources")
        self.assertEqual(tree("from-new"), tree("from-legacy"))
        listed = git(self.repo, "ls-tree", "-r", "--name-only", "scenario/from-new").splitlines()
        for rel in (
            "resources/worklist.json",
            "resources/.claim-intervals.json",
            "resources/.worklist-authorization.json",
            "resources/worklist-drafts/dependency-prepare.md",
            "resources/feedback-drafts/1-dependency-prepare.md",
        ):
            self.assertIn(rel, listed)
        self.assertFalse(any(p.startswith(".bram/") or "migrated-from" in p for p in listed))

    def test_capture_turns_a_stumbled_state_into_a_scenario(self) -> None:
        self.new("starting", ["supersession"])
        stumbled = self.repo / "demo/supersession.txt"
        stumbled.write_text(stumbled.read_text() + "human found this state\n")

        tip = demo.capture_scenario(self.repo, "stumbled")
        expected = worktree_snapshot(self.repo)
        self.assertEqual(git(self.repo, "rev-parse", "scenario/stumbled"), tip)
        self.assertIn("human found this state", stumbled.read_text())
        stumbled.write_text("lost\n")
        demo.use_scenario(self.repo, "stumbled")
        self.assertEqual(worktree_snapshot(self.repo), expected)

    def test_use_activates_only_the_selected_scenario_refs(self) -> None:
        self.new("one", ["disjoint-entanglement"])
        one_refs = claim_refs(self.repo)
        demo.new_scenario(self.repo, "two", ["dependency"])
        two_refs = claim_refs(self.repo)
        self.assertNotEqual(one_refs, two_refs)
        self.assertTrue(set(one_refs).isdisjoint(two_refs))

        demo.use_scenario(self.repo, "one")
        self.assertEqual(claim_refs(self.repo), one_refs)
        claims = json.loads(demo.state_path(self.repo, demo.CLAIMS).read_text())["intervals"]
        self.assertTrue(all("disjoint-entanglement" in item for record in claims for item in record["ids"]))

    def test_add_starter_is_live_until_captured(self) -> None:
        self.new("base", ["dependency"])
        demo.add_starter(self.repo, "expired-authorization")
        auth = json.loads(demo.state_path(self.repo, demo.AUTH).read_text())
        self.assertEqual(auth["issuedAtMs"], 1)
        self.assertIn("expired-authorization", demo.state_path(self.repo, demo.WORKLIST).read_text())
        demo.capture_scenario(self.repo, "with-expired-auth")
        demo.reset_scenario(self.repo)
        self.assertEqual(json.loads(demo.state_path(self.repo, demo.AUTH).read_text())["issuedAtMs"], 1)

    def test_refuses_unmarked_nonempty_remote_and_source_targets(self) -> None:
        unmarked = Path(self.temp.name) / "unmarked"
        unmarked.mkdir()
        (unmarked / "keep.txt").write_text("important\n")
        with self.assertRaises(demo.DemoError):
            demo.initialize_repo(unmarked)
        self.assertTrue((unmarked / "keep.txt").exists())
        with self.assertRaises(demo.DemoError):
            demo.validate_demo(demo.SOURCE_ROOT)

        self.new()
        git(self.repo, "remote", "add", "origin", "https://example.invalid/demo.git")
        with self.assertRaises(demo.DemoError):
            demo.reset_scenario(self.repo)

    def test_environment_scrub_removes_every_parent_session_marker(self) -> None:
        # Spelled out, not read from AGENT_ENV_KEYS: a missing name must fail.
        markers = (
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_BRIDGE_SESSION_ID",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_EXECPATH",
            "CODEX_THREAD_ID",
            "OPENCODE_SESSION_ID",
            "ANTIGRAVITY_CONVERSATION_ID",
            "ANTIGRAVITY_ROOT_CONVERSATION_ID",
        )
        env = {key: "secret" for key in markers}
        env["KEEP_ME"] = "yes"
        clean = demo.scrub_agent_environment(env)
        self.assertEqual([key for key in markers if key in clean], [])
        self.assertEqual(clean["KEEP_ME"], "yes")
        self.assertEqual(clean["BRAM_TRACE"], "1")
        self.assertEqual(clean["BRAM_DEMO_INSTANCE"], "1")

    def test_stale_binary_is_rejected_before_launch(self) -> None:
        fake = Path(self.temp.name) / "stale-bram"
        fake.write_text("#!/bin/sh\nexit 0\n")
        fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
        os.utime(fake, (1, 1))
        # Anchored: the can't-check refusal also says "stale Bram binary".
        with self.assertRaisesRegex(demo.DemoError, "^stale Bram binary:"):
            demo.assert_binary_current(fake)

    def test_binary_check_refuses_when_git_cannot_list_sources(self) -> None:
        # demo-launcher-stale-check-fails-closed: a folder git can't list
        # stands in for Codex's sandbox, where git couldn't read its config.
        fake = Path(self.temp.name) / "any-bram"
        fake.write_text("#!/bin/sh\nexit 0\n")
        not_a_repo = Path(self.temp.name) / "not-a-repo"
        not_a_repo.mkdir()
        old_root = demo.SOURCE_ROOT
        old_ceiling = os.environ.get("GIT_CEILING_DIRECTORIES")
        try:
            demo.SOURCE_ROOT = not_a_repo
            os.environ["GIT_CEILING_DIRECTORIES"] = self.temp.name
            with self.assertRaisesRegex(demo.DemoError, "can't check for a stale Bram binary"):
                demo.assert_binary_current(fake)
        finally:
            demo.SOURCE_ROOT = old_root
            if old_ceiling is None:
                os.environ.pop("GIT_CEILING_DIRECTORIES", None)
            else:
                os.environ["GIT_CEILING_DIRECTORIES"] = old_ceiling

    @unittest.skipIf(os.name == "nt", "the PowerShell launcher is smoked on Windows")
    def test_launch_smoke_records_exact_pid_scrubbed_env_and_stderr(self) -> None:
        self.new("launch", ["unattributed"])
        fake = Path(self.temp.name) / "fake-bram"
        fake.write_text(
            "#!/usr/bin/env python3\n"
            "import json, os, pathlib, signal, sys, time\n"
            "repo = pathlib.Path(sys.argv[1])\n"
            "(repo / 'launch-env.json').write_text(json.dumps(dict(os.environ)))\n"
            "print('fake bram stderr', file=sys.stderr, flush=True)\n"
            "signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))\n"
            "while True: time.sleep(.05)\n"
        )
        fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
        old = {key: os.environ.get(key) for key in demo.AGENT_ENV_KEYS}
        try:
            os.environ.update({key: "must-not-leak" for key in demo.AGENT_ENV_KEYS})
            record = demo.launch_demo(self.repo, fake)
            env_path = self.repo / "launch-env.json"
            deadline = time.monotonic() + 3
            while not env_path.exists() and time.monotonic() < deadline:
                time.sleep(.02)
            self.assertTrue(env_path.exists())
            child_env = json.loads(env_path.read_text())
            self.assertTrue(all(key not in child_env for key in demo.AGENT_ENV_KEYS))
            self.assertEqual(child_env["BRAM_TRACE"], "1")
            with self.assertRaisesRegex(demo.DemoError, "stop the running demo PID"):
                demo.new_scenario(self.repo, "must-not-reset-live", ["dependency"])
            self.assertEqual(demo.stop_demo(self.repo), record["pid"])
            self.assertFalse((self.repo / ".git/bram-demo/process.json").exists())
            self.assertIn("fake bram stderr", Path(record["log"]).read_text())
        finally:
            for key, value in old.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

    def test_stop_leaves_a_process_that_reused_the_recorded_pid(self) -> None:
        self.new("reused", ["unattributed"])
        other = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        pid_path = demo._runtime_root(self.repo.resolve()) / "process.json"
        try:
            demo.write_json(pid_path, {
                "pid": other.pid,
                "repo": str(self.repo.resolve()),
                "startedAtMs": int((time.time() - 86_400) * 1000),
            })
            self.assertIsNone(demo.status(self.repo)["pid"])
            self.assertEqual(demo.stop_demo(self.repo), 0)
            self.assertIsNone(other.poll(), "the unrelated process still runs")
            self.assertFalse(pid_path.exists())
        finally:
            other.kill()
            other.wait()

    def test_unix_launcher_smoke_delegates_to_shared_engine(self) -> None:
        if os.name == "nt":
            self.skipTest("Unix launcher")
        self.new("wrapper", ["many-claimants"])
        wrapper = SCRIPT.with_name("demo-instance.sh")
        proc = subprocess.run(
            ["sh", str(wrapper), "--repo", str(self.repo), "status", "--json"],
            check=True,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        self.assertEqual(json.loads(proc.stdout)["activeScenario"], "wrapper")

    def test_process_alive_answers_live_dead_and_unqueryable(self) -> None:
        """demo-instance-liveness-on-windows.

        `os.kill(pid, 0)` has no meaning on Windows and raised an uncaught
        OSError, so `stop` and `launch` both died before acting — `stop`
        without stopping anything. Both branches must keep one contract:
        True when the process exists (including when it cannot be queried),
        False when it does not.
        """
        self.assertTrue(demo._process_alive(os.getpid()), "this interpreter is live")

        reaped = subprocess.Popen([sys.executable, "-c", "pass"])
        reaped.wait()
        self.assertFalse(demo._process_alive(reaped.pid), "an exited child is not live")

        self.assertFalse(demo._process_alive(999_999), "an absurd pid is not live")

        if os.name == "nt":
            # pid 4 is the Windows System process: live, and not queryable by
            # an unprivileged caller. This is the arm that mirrors POSIX's
            # PermissionError, and the one a naive port gets wrong.
            self.assertTrue(demo._process_alive(4), "System is live but unqueryable")

    def test_windows_launcher_carries_disk_serving_and_build_guards(self) -> None:
        script = SCRIPT.with_name("demo-instance.ps1").read_text()
        self.assertIn("New-Item -ItemType Junction", script)
        self.assertIn("Half-built debug artifacts", script)
        self.assertIn("VsDevCmd", script)
        self.assertNotIn("HardLink", script)


class BareReplaceTests(unittest.TestCase):
    """`new --bare --replace` deletes only a bare fixture or an empty folder."""

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.repo = root / "p5.js"
        home = root / "home"
        home.mkdir()
        old = os.environ.get("HOME")
        os.environ["HOME"] = str(home)
        self.addCleanup(
            lambda: os.environ.pop("HOME") if old is None else os.environ.update(HOME=old)
        )

    def replace(self) -> Path:
        return demo.new_bare(self.repo, "x", demo.BARE_STARTERS[0], replace=True)

    def assert_refused_and_kept(self) -> None:
        keep = self.repo / "keep.txt"
        keep.write_text("mine")
        sessions = demo._claude_project_dir(self.repo)
        sessions.mkdir(parents=True)
        with self.assertRaises(demo.DemoError):
            self.replace()
        self.assertEqual(keep.read_text(), "mine")
        self.assertTrue(sessions.is_dir())

    def test_an_unmarked_folder_is_refused_and_kept(self) -> None:
        self.repo.mkdir()
        self.assert_refused_and_kept()

    def test_a_git_demo_repo_is_refused_and_kept(self) -> None:
        self.repo.mkdir()
        (self.repo / demo.MARKER).write_text(json.dumps({"kind": "bram-synthetic-demo"}))
        self.assert_refused_and_kept()

    def test_claude_folder_names_match_claudes(self) -> None:
        for path, name in (
            ("/Users/jon/p5.js", "-Users-jon-p5-js"),
            ("C:\\Users\\jon\\my_x y", "C--Users-jon-my-x-y"),
            ("/a/\u00e9\U0001f600", "-a----"),
        ):
            self.assertEqual(demo._claude_project_name(path), name)

    def test_status_reads_the_record_bram_was_told_to_write(self) -> None:
        demo.new_bare(self.repo, "x", demo.BARE_STARTERS[0], git=True)
        scratch = self.repo.parent / "scratch"
        scratch.mkdir()
        (scratch / "folders.json").write_text(
            json.dumps({"folders": {demo._folder_mode_key(str(self.repo)): {"mode": "freestyle"}}})
        )
        self.assertIsNone(demo.status(self.repo)["recordedMode"])
        old = os.environ.get("BRAM_USER_STATE_DIR")
        os.environ["BRAM_USER_STATE_DIR"] = str(scratch)
        try:
            value = demo.status(self.repo)
        finally:
            if old is None:
                del os.environ["BRAM_USER_STATE_DIR"]
            else:
                os.environ["BRAM_USER_STATE_DIR"] = old
        self.assertEqual(value["recordedMode"], "freestyle")
        self.assertTrue(value["git"])
        self.assertEqual(demo._folder_mode_key("C:\\Users\\a\\x"), "C:/Users/a/x")

    def test_the_refusal_names_the_sessions_replace_leaves(self) -> None:
        demo.new_bare(self.repo, "x", demo.BARE_STARTERS[0])
        with self.assertRaisesRegex(demo.DemoError, "Codex, OpenCode and Antigravity"):
            demo.new_bare(self.repo, "x", demo.BARE_STARTERS[0])

    def test_a_bare_fixture_is_replaced(self) -> None:
        demo.new_bare(self.repo, "x", demo.BARE_STARTERS[0])
        stray = self.repo / demo.BARE_STATE_DIR / "stray"
        stray.parent.mkdir(exist_ok=True)
        stray.write_text("old")
        self.assertIn("p5-js", demo._claude_project_dir(self.repo).name)
        sessions = demo._claude_project_dir(self.repo)
        sessions.mkdir(parents=True)
        session = sessions / "a.jsonl"
        session.write_text(json.dumps({"cwd": str(self.repo)}) + "\n")
        self.replace()
        self.assertFalse(sessions.exists(), "the fixture's own sessions go too")
        sessions.mkdir()
        session.write_text(json.dumps({"cwd": str(self.repo.with_name("p5-js"))}) + "\n")
        self.replace()
        self.assertTrue(session.is_file(), "another folder's sessions stay")
        self.assertFalse(stray.exists())
        self.assertTrue(demo.is_bare(self.repo))


if __name__ == "__main__":
    unittest.main()
