import importlib.util
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).resolve().parents[1] / "membership-starter-check.py"
SPEC = importlib.util.spec_from_file_location("membership_starter_check", SCRIPT)
assert SPEC and SPEC.loader
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

FRESH = "[claim-interval] op=membership paths=1 a=1 b=1 cached=false fresh=true"
BROKEN = "[claim-interval] op=membership-unexplained path=x"


class LaunchLinesTests(unittest.TestCase):
    def test_a_launch_is_judged_by_its_own_lines(self) -> None:
        """The launch starts a new, shorter trace; lines were skipped by the
        old one's length."""
        with tempfile.TemporaryDirectory() as folder:
            repo = Path(folder)
            log = check.bram_state.trace_log(repo)
            log.parent.mkdir(parents=True)
            old = [f"[2026-12-20T10:00:0{n}.000Z] {FRESH}" for n in range(9)]
            log.write_text("\n".join(old) + "\n")
            launched_at = "2026-12-20T10:01:00.000"
            self.assertEqual(check.lines_since(repo, launched_at), [])
            new = [f"[2026-12-20T10:01:01.000Z] {BROKEN}", f"[2026-12-20T10:01:02.000Z] {FRESH}"]
            log.write_text("\n".join(new) + "\n")
            self.assertEqual(check.wait_for_fresh(repo, launched_at, 5), new)

    def test_a_starter_that_holds_the_start_is_not_offered(self) -> None:
        for starter in check.demo_instance.HELD_STARTERS:
            self.assertNotIn(starter, check.STARTERS)


if __name__ == "__main__":
    unittest.main()
