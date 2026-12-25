"""`uv run --no-project python -m unittest test_summary`: the recall limit for reused vectors."""

import json
import pathlib
import tempfile
import unittest

import summary


def run(engine, load, aged, rebuilt, mode="common"):
    r = {"engine": engine, "mode": mode, "checkpoints": [{"recall": load}, {"recall": aged}]}
    if rebuilt is not None:
        r["rebuild_under_load"] = {"recall_after": rebuilt}
    return r


class RecallLimit(unittest.TestCase):
    # the 1,000,000-row reuse check
    ROWS = [run("diskann3", 0.9638, 0.9494, 0.9483), run("tiervec", 0.9693, 0.9516, 0.9456)]

    def test_one_limit_from_the_smallest_share(self):
        self.assertAlmostEqual(summary.recall_limit(self.ROWS), 0.95 - min(0.9638 - 0.9483, 0.9693 - 0.9456))
        self.assertEqual(f"{summary.recall_limit(self.ROWS):.4f}", "0.9345")

    def test_references_are_not_compared(self):
        more = [run("none", 0.0, 0.0, 0.0, "none"), run("vec1", 1.0, 1.0, None, "vec1")]
        self.assertEqual(summary.recall_limit(self.ROWS + more), summary.recall_limit(self.ROWS))

    def test_the_median_of_an_engine_and_no_negative_share(self):
        rows = [run("a", 0.97, 0.95, b) for b in (0.90, 0.96, 0.969)]
        self.assertAlmostEqual(summary.recall_limit(rows), 0.94)
        self.assertAlmostEqual(summary.recall_limit([run("a", 0.96, 0.95, 0.97)]), 0.95)

    def test_an_engine_without_a_rebuild_is_judged_by_the_others_limit(self):
        self.assertEqual(summary.recall_limit(self.ROWS + [run("x", 0.97, 0.9, None)]), summary.recall_limit(self.ROWS))
        self.assertEqual(summary.recall_limit([run("x", 0.97, 0.9, None)]), 0.95)

    def test_a_recall_at_the_limit_passes(self):
        limit = summary.recall_limit([run("a", 0.9601, 0.95, 0.9481)])
        self.assertEqual(limit, 0.938)
        ok = {"sched_p99_us": 100_000, "sched_max_us": 1_000_000}
        r = {"mode": "common", "recall_min": 0.938, "checkpoints": [{"recall": 0.9601}, {"recall": 0.938, "reused": True}],
             "stream": {"aborted": False, "search": ok, "add": ok, "update": ok, "delete": ok}}
        self.assertEqual(summary.recall_rows(r, limit)["meets limits, adjusted recall limit"], "yes")
        self.assertFalse(summary.meets({**r, "checkpoints": [{"recall": 0.9601}, {"recall": 0.9379, "reused": True}]}, limit))
        for bad in ({"aborted": True}, {"search": {**ok, "sched_p99_us": 100_001}}, {"add": {**ok, "sched_max_us": 1_000_001}}):
            self.assertFalse(summary.meets({**r, "stream": {**r["stream"], **bad}}, limit))
    def test_the_lowered_limit_holds_only_after_the_first_reused_vector(self):
        ok = {"sched_p99_us": 1, "sched_max_us": 1}
        def aged(load, before, after):
            return {"stream": {"aborted": False, "search": ok, "add": ok, "update": ok, "delete": ok},
                    "checkpoints": [{"recall": load}, {"recall": before, "reused": False}, {"recall": after, "reused": True}]}
        self.assertTrue(summary.meets(aged(0.95, 0.95, 0.94), 0.94))
        self.assertFalse(summary.meets(aged(0.9499, 0.95, 0.94), 0.94))  # at the load
        self.assertFalse(summary.meets(aged(0.95, 0.9499, 0.94), 0.94))  # before reuse
        self.assertFalse(summary.meets(aged(0.95, 0.95, 0.9399), 0.94))  # after it


class Waves(unittest.TestCase):
    def test_the_wave_names_the_column_only_beside_another(self):
        with tempfile.TemporaryDirectory() as d:
            paths = []
            for folder, wave in (("first", None), ("second", "2")):
                p = pathlib.Path(d, folder, "result.jsonl")
                p.parent.mkdir()
                p.write_text(json.dumps({"engine": "a"}) + "\n")
                if wave:
                    (p.parent / "WAVE").write_text(wave + "\n")
                paths.append(str(p))
            self.assertEqual([r["engine"] for r in summary.lines_of(paths)], ["a, wave 1", "a, wave 2"])
            self.assertEqual([r["engine"] for r in summary.lines_of(paths[1:])], ["a"])
            pathlib.Path(paths[1]).write_text(json.dumps({"engine": "a", "threads": 1}) + "\n")
            with self.assertRaises(SystemExit):
                summary.lines_of(paths)


if __name__ == "__main__":
    unittest.main()
