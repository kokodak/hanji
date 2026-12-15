import unittest
from unittest.mock import patch

import run


def record(open_ns):
    return {
        "init_ns": 1_000_000, "new_ns": 200_000, "open_ns": open_ns,
        "typing_ns": list(range(1, 21)), "scroll_ns": [200_000, 300_000],
        "empty_bytes": 2**20, "open_bytes": 2**21, "peak_bytes": 2**22,
    }


class BenchmarkTests(unittest.TestCase):
    def test_pools_individual_events_and_uses_nearest_rank(self):
        stats = run.summarize([record(1_000_000), record(3_000_000)])
        self.assertEqual(stats["open_ns"]["median"], 2_000_000)
        self.assertEqual(stats["typing_ns"], {
            "count": 40, "median": 10.5, "p95": 19, "max": 20,
        })

    def test_reports_ms_and_mib_in_fixed_column_order(self):
        stats = run.summarize([record(3_000_000)])
        table = run.report({"note": {"summary": dict(reversed(list(stats.items())))}})
        self.assertIn("| note | 1.00 | 0.20 | 3.00 | 0.00 | 0.30 | 1.00 | 2.00 | 4.00 |", table)

    def test_rejects_missing_or_repeated_result_lines(self):
        for output in ("running 0 tests", "HANJI_BENCH {}\nHANJI_BENCH {}\n"):
            with patch("run.subprocess.check_output", return_value=output):
                with self.assertRaises(RuntimeError):
                    run.measure("test-bin", "input.md")

    def test_rejects_empty_series(self):
        data = record(1)
        data["typing_ns"] = []
        with self.assertRaises(ValueError):
            run.summarize([data])
