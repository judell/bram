import importlib.util
import json
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("switch_matrix", ROOT / "scripts" / "switch-matrix.py")
assert SPEC and SPEC.loader
matrix = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(matrix)


class RecordSaysTests(unittest.TestCase):
    def test_reads_every_agents_record(self) -> None:
        codex = (ROOT / "docs/agent-specimens/codex/transcript-record.jsonl").read_text()
        said = "Run the shell command: echo hello-specimen"
        self.assertTrue(
            any(matrix.record_says(json.loads(line), "rollout-x", "user", said) for line in codex.splitlines())
        )
        claude = {"sessionId": "s1", "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}}
        self.assertTrue(matrix.record_says(claude, "s1", "assistant", "ok"))
        self.assertFalse(matrix.record_says(claude, "s2", "assistant", "ok"))
        self.assertFalse(matrix.record_says(claude, "s1", "user", "ok"))
        # Bram's Antigravity export has no session id on its lines.
        agy = {"type": "user", "timestamp": "t", "message": {"role": "user", "content": "[bram: note]\n\nhi"}}
        self.assertTrue(matrix.record_says(agy, "s1", "user", "hi"))


if __name__ == "__main__":
    unittest.main()
