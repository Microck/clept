"""python3 -m unittest discover -s bench

test-trials.json.gz has real trials of three screenshot tools, which Enquadre's benchmark measured on
Blacksmith's Windows machine: the machine itself, all press times, memory samples and file lists, and
the times to open an editor in the place of the search. What Enquadre does not record is filled in
(the self-test, the floor, the filling, the recall, `detail`, the power and the place). Replace it with the first real run of
Clept and its rivals.
"""

import copy
import json
import tempfile
import unittest
from pathlib import Path

import gate
from desktop import report

TRIALS = gate.load(Path(__file__).parent / "test-trials.json.gz")
COMMIT = "0" * 40


class GateTest(unittest.TestCase):
    def setUp(self):
        self.roster = copy.deepcopy(TRIALS["roster"])
        self.own, *rivals = copy.deepcopy(TRIALS["runs"])
        self.baseline = {"schema": 1, "runs": rivals}

    def check(self, run=None):
        return gate.check(run or self.own, self.baseline, self.roster, COMMIT)

    def assert_refused(self, reason, run=None):
        with self.assertRaisesRegex(ValueError, reason):
            self.check(run)

    def rivals_on(self, processor):
        """The same rivals once more, from a machine with another processor."""
        runs = copy.deepcopy(TRIALS["runs"][1:])
        for run in runs:
            run["environment"]["cpu"]["name"] = processor
        return runs

    def test_every_metric_is_compared_with_the_best_rival(self):
        report = self.check()
        rivals = {row["metric"]: row["rival"] for row in report["rows"]}
        self.assertEqual(list(rivals), list(gate.METRICS))
        self.assertEqual(rivals["open_ms"], "ksnip")
        # 163.1 ms against the 45.6 ms of ksnip. PicPick alone would have been beaten.
        self.assertEqual([row["metric"] for row in report["rows"] if not row["passed"]], ["search_ms"])
        self.assertFalse(report["passed"])
        text = gate.as_markdown(report)
        self.assertIn("does not win 1 of 7 metrics: Search, ms 163.1 against 45.6 of ksnip.", text)
        self.assertIn("would fail", text)

    def test_passes_when_every_rival_is_beaten(self):
        del self.roster["tools"]["ksnip"]
        self.baseline["runs"] = [run for run in self.baseline["runs"] if run["tool"] != "ksnip"]
        self.assertTrue(self.check()["passed"])

    def test_a_tie_is_not_a_win(self):
        self.own["package"]["bytes"] = self.baseline["runs"][0]["package"]["bytes"]
        row = next(row for row in self.check()["rows"] if row["metric"] == "download_bytes")
        self.assertFalse(row["passed"])

    def test_the_first_press_stays_apart_from_the_median(self):
        before = gate.measure(self.own)
        self.own["trials"]["open"][0]["drawn_ms"] = 9000.0
        after = gate.measure(self.own)
        self.assertEqual((after["open_first_ms"], after["open_ms"]), (9000.0, before["open_ms"]))

    def test_native_ranking_requires_spaced_writes_and_complete_history(self):
        run = self.own
        count = run["count"]
        run.update(tool="clept", saved=count)
        for row in run["trials"]["floor"]:
            row["top"] = "clept-bench"
        fill, = run["trials"]["fill"]
        fill.update(shortest_ms=300, longest_ms=614)

        def measure():
            return report.measured(run, "clept", run["environment"], count)

        self.assertEqual(list(measure()), list(gate.METRICS))
        fill["shortest_ms"] = 299
        with self.assertRaisesRegex(ValueError, "too close together"):
            measure()
        fill["shortest_ms"] = 300
        run["saved"] -= 1
        with self.assertRaisesRegex(ValueError, f"kept {count - 1} of {count}"):
            measure()

    def test_compares_only_with_the_rivals_of_the_same_processor(self):
        faster = self.rivals_on("Another")
        for run in faster:
            for row in run["trials"]["open"]:
                row["drawn_ms"] = 1.0
        self.baseline["runs"] += faster
        self.assertEqual(self.check()["rows"][1]["rival"], "ksnip")
        self.assertGreater(self.check()["rows"][1]["best"], 1.0)
        self.own["environment"]["cpu"]["name"] = "Another"
        self.assertEqual(self.check()["rows"][1]["best"], 1.0)

    def test_another_machine_is_never_a_comparison(self):
        for reason, name, value in (
            ("never measured on this processor, Another, 4 logical", "cpu", {"name": "Another", "logical": 4}),
            ("another Windows", "os", {"caption": "Windows 11", "version": "10.0.26200", "revision": 1}),
            ("another graphics", "gpu", []),
            ("another display", "display", {"width": 2560}),
            ("another timer", "timer", {"sources_sha256": "0" * 64}),
            ("another memory", "memory", 8 * 2**30),
        ):
            with self.subTest(name):
                run = copy.deepcopy(self.own)
                run["environment"][name] = value
                report = self.check(run)
                self.assertRegex(report["not_compared"], reason)
                self.assertFalse(report["passed"])
                self.assertFalse(any("best" in row for row in report["rows"]))
                self.assertIn("**NOT COMPARED.", gate.as_markdown(report))

    def test_only_skip_a_complete_current_set_before_installing_rivals(self):
        machine = gate.machine_of(self.own)
        parts = (self.own["count"], machine["processor"], machine["Windows"], machine["timer"])
        self.assertTrue(gate.covered(self.baseline, self.roster, *parts))
        for i, other in enumerate([9001, "Other", "Windows 11", "other timer"]):
            self.assertFalse(gate.covered(self.baseline, self.roster, *parts[:i], other, *parts[i + 1:]))
        rival = self.baseline["runs"][0]
        rival["version"] = "previous"
        self.assertFalse(gate.covered(self.baseline, self.roster, *parts))
        self.baseline["runs"].pop(0)
        self.assertFalse(gate.covered(self.baseline, self.roster, *parts))

    def test_an_update_of_windows_is_reported_and_still_compared(self):
        before = self.own["environment"]["os"]["revision"]
        self.own["environment"]["os"]["revision"] = before + 1
        self.own["environment"]["memory"] += 1024
        report = self.check()
        self.assertIsNone(report["not_compared"])
        self.assertIn(f"another revision of Windows: {before}.", gate.as_markdown(report))

    def test_several_machines_of_one_kind_give_their_median(self):
        for offset in (10.0, 20.0):
            runs = copy.deepcopy(TRIALS["runs"][1:])
            for run in runs:
                for row in run["trials"]["search"]:
                    row["drawn_ms"] += offset
            self.baseline["runs"] += runs
        row = next(row for row in self.check()["rows"] if row["metric"] == "search_ms")
        self.assertAlmostEqual(row["best"], 45.6 + 10, places=1)

    def test_the_laptop_and_github_never_mix(self):
        self.own["environment"]["place"] = "laptop"
        self.assert_refused("only a machine of GitHub")
        self.own["environment"]["place"] = "github"
        self.baseline["runs"][0]["environment"]["place"] = "laptop"
        self.assert_refused("not measured on the github machine")

    def test_refuses_broken_evidence(self):
        def spoil(name, row, **fields):
            return lambda run: run["trials"][name][row].update(fields)

        cases = {
            "expected 21 trials": lambda run: run["trials"]["open"].pop(),
            "search 4: not a measurement": spoil("search", 4, drawn_ms=None),
            "open 3: timed a window of explorer.exe": spoil("open", 3, top="explorer.exe/Shell_TrayWnd"),
            "open 3: the list did not close": spoil("open", 3, escapes=None),
            "open 3: the list looks empty": spoil("open", 3, detail=1900),
            "used: the tool was gone": spoil("used", 0, processes=0),
            "not hold all of the clips": spoil("recall", 9, found=False),
            "not all copied": spoil("fill", 0, copied=499),
            "failed its own test": spoil("selftest", 1, passed=False),
            "limit of the tool": lambda run: run.update(items=200),
            "another plan": lambda run: run["plan"].update(idle_seconds=10),
            "measured 1+ instead": lambda run: run.update(commit="1" * 40),
        }
        for reason, break_it in cases.items():
            with self.subTest(reason):
                run = copy.deepcopy(self.own)
                break_it(run)
                self.assert_refused(reason, run)

    def test_refuses_an_incomplete_or_other_baseline(self):
        rival = self.baseline["runs"][0]
        rival["version"] = "0.1"
        self.assert_refused("another version")
        self.baseline["runs"].remove(rival)
        self.assert_refused("expected .*ksnip.*, found")

    def test_new_sets_join_the_baseline_and_replace_what_is_old(self):
        def processors(baseline):
            return [run["environment"]["cpu"]["name"] for run in baseline["runs"]]

        first = processors(self.baseline)
        both = gate.merge(self.baseline, self.rivals_on("Another"), self.roster)
        self.assertEqual(processors(both), first + ["Another"] * 2)
        self.assertEqual(processors(gate.merge(both, self.rivals_on("Another"), self.roster)), processors(both))
        with self.assertRaisesRegex(ValueError, "expected"):
            gate.merge(self.baseline, self.rivals_on("Another")[:1], self.roster)
        newer = self.rivals_on("Another")
        for run in newer:
            run["environment"]["timer"] = {"sources_sha256": "0" * 64}
        self.assertEqual(processors(gate.merge(both, newer, self.roster)), ["Another"] * 2)

    def test_says_which_history_was_not_measured(self):
        longer = copy.deepcopy(self.baseline["runs"])
        for run in longer:
            run.update(count=9000, items=9000)
            run["trials"]["fill"][0]["copied"] = 9000
        self.baseline["runs"] += longer
        report = self.check()
        self.assertEqual(report["not_measured"], [9000])
        self.assertIn("also measured with 9,000 clips", gate.as_markdown(report))
        self.baseline["runs"] = longer
        self.assertRegex(self.check()["not_compared"], "not with 500 clips")

    def test_without_a_baseline_it_only_shows_the_numbers(self):
        self.baseline["runs"] = []
        report = self.check()
        self.assertFalse(report["passed"])
        self.assertIn("no baseline of the rivals yet", gate.as_markdown(report))

    def test_only_the_switch_turns_a_loss_into_a_failure(self):
        report = self.check()
        self.assertEqual(gate.exit_code(report | {"blocking": False}), 0)
        self.assertEqual(gate.exit_code(report | {"blocking": True}), 1)
        self.assertEqual(gate.exit_code(report | {"blocking": True, "passed": True}), 0)

    def test_reads_the_folder_of_a_run(self):
        # As PowerShell writes it, with the byte order mark of its older versions.
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            run = copy.deepcopy(self.own)
            for trial, rows in run.pop("trials").items():
                (folder / f"{trial}.jsonl").write_text("\r\n".join(map(json.dumps, rows)), encoding="utf-8-sig")
            (folder / "environment.json").write_text(json.dumps(run.pop("environment")), encoding="utf-8-sig")
            with self.assertRaisesRegex(ValueError, "did not finish"):
                gate.read_run(folder)
            (folder / "run.json").write_text(json.dumps(run), encoding="utf-8-sig")
            self.assertEqual(gate.read_run(folder), self.own)

    def test_the_roster_pins_every_rival(self):
        roster = gate.load(gate.TOOLS)
        for name, tool in roster["tools"].items():
            if name != roster["own"]:
                for package in (tool, tool | tool.get("laptop", {})):
                    self.assertRegex(package["sha256"], "^[0-9a-f]{64}$")
                    self.assertIn(tool["version"], package["url"])

    def test_the_stored_baseline_is_valid(self):
        if not gate.BASELINE.exists():
            self.skipTest("there is none yet")
        gate.rivals_of(gate.load(gate.BASELINE), gate.load(gate.TOOLS))


if __name__ == "__main__":
    unittest.main()
