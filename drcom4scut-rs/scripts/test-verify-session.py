"""Positive and deliberately corrupted offline host transcripts."""
from pathlib import Path
from runpy import run_path
import unittest

module = run_path(str(Path(__file__).with_name("verify-session.py")))
verify = module["verify"]
stats = module["stats"]


def transcript():
    kinds = ("None ManagerPanic WorkerPanic DnsWait BlockedOpen NoRoute NoEap "
             "Night MissingDevice PartialSpawn LogDisabled LogUnwritable Rejected None").split()
    sample = "sample cycle={} threads=1 handles=1 private_bytes=1 working_set=1 cpu_100ns=1"
    lines = [sample.format(0)]
    for number in range(1, 5):
        lines.append(f"round={number}/4")
        for index, kind in enumerate(kinds):
            role = "normal" if not index else "fault" if index < 13 else "recovery"
            ms = 3100 if index == 4 else 0 if index < 13 else 999
            if index == 1:
                lines.append("Authentication worker panicked; stopping session.")
            lines.append(f"scenario cycle={index} kind={kind} elapsed_ms=5000 stop_ms={ms} "
                         f"ready_wakes=0 fallback_wakes=0 endpoints=0 round={number} role={role}")
            lines.append(sample.format(index))
        lines.append("cycles=1 + 13 fault/recovery scenarios; active endpoints=0")
        for row in ["normal count=1 p50=0 p95=0 max=0", "fault count=12 p50=0 p95=0 max=3100",
                    "recovery count=1 p50=999 p95=999 max=999"]:
            lines.append(f"stop_ms round={number} role={row}")
    lines.append("evidence=isolated")
    return "\n".join(lines)


class TranscriptTests(unittest.TestCase):
    def test_indices(self):
        self.assertEqual(stats([]), (0, None, None, None))
        self.assertEqual(stats([0]), (1, 0, 0, 0))
        self.assertEqual(stats([9, 1]), (2, 9, 1, 9))
        self.assertEqual(stats(range(100)), (100, 50, 94, 99))

    def test_four_rounds(self):
        results = verify(transcript(), 1, 4)
        self.assertEqual([r["normal_ms"] for r in results], [[0]] * 4)

    def test_bad_rows(self):
        original = transcript()
        row = original.splitlines()[2]
        for before, after in [(row, ""), (row, row + "\n" + row), ("round=2/4", "round=3/4"),
                              ("role=normal", "role=recovery"), ("role=fault", "role=normal"),
                              ("p95=0", "p95=1"), ("endpoints=0", "endpoints=1"),
                              ("cycle=1 ", "cycle=2 "), ("kind=Rejected", "kind=None"),
                              ("count=12", "count=13"), ("evidence=isolated", ""),
                              ("round=3 role=", "round=2 role="), ("sample cycle=1", "sample cycle=2"),
                              ("stop_ms=0", "stop_ms=0 stop_ms=1")]:
            with self.subTest(before=before, after=after), self.assertRaises(ValueError):
                verify(original.replace(before, after, 1), 1, 4)
        with self.assertRaises(ValueError):
            verify(original[:len(original)//2], 1, 4)


if __name__ == "__main__":
    unittest.main()
