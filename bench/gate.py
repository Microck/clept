#!/usr/bin/env python3
"""Reads the folders that measure.ps1 writes and compares Clept with the stored rivals.

  gate.py show <folder>...                                  checks the evidence and prints the numbers
  gate.py baseline <folder>...                              stores the rivals with every trial
  gate.py check <folder> --commit <sha> [--report <file>]   Clept against the rivals on the same kind of machine
  gate.py laptop <folder>...                                stores the numbers of the laptop, apart from all others
  gate.py timer <folder>                                    which timer this is, for timer.json
  gate.py covered <machine.json>                            whether a rival run is needed on this worker

Every number comes from the trials, here and each time. No stored median is ever read.
"""

import argparse
import gzip
import hashlib
import json
import math
import os
import statistics
import sys
from pathlib import Path

# The one switch. False: a metric that Clept loses, or a machine without a baseline, is reported and the
# check passes. True: both fail. Broken evidence fails either way.
BLOCKING = False

HERE = Path(__file__).parent
TOOLS = HERE / "windows" / "tools.json"
BASELINE = HERE / "windows" / "baseline.json.gz"
LAPTOP = HERE / "windows" / "laptop.json.gz"

# What a run must have done to count. measure.ps1 has the same numbers.
PLAN = {"gap_ms": 300, "idle_seconds": 180, "idle": 12, "opens": 21, "searches": 11, "used": 6}
SELFTESTS, RECALLS = 3, 10
# The border of an empty list alone has about 2,000 pixels of detail.
LEAST_DETAIL = 3000

METRICS = {
    "open_first_ms": "First press after the idle time, ms",
    "open_ms": "Later presses, ms",
    "search_ms": "Search, ms",
    "idle_mib": "Memory when idle, MiB",
    "used_mib": "Memory after use, MiB",
    "download_bytes": "Download, bytes",
    "installed_bytes": "Installed, bytes",
}
TRIALS = ("selftest", "floor", "fill", "idle", "open", "search", "used", "recall")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def positive(value, label):
    require(type(value) in (int, float) and math.isfinite(value) and value > 0, f"{label}: not a measurement: {value}")
    return value


# ------------------------------------------------------------------------------------------- reading


def load(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8-sig") as stream:
        return json.load(stream)


def read_run(folder):
    require((folder / "run.json").is_file(), f"{folder}: the run did not finish")
    lines = {name: (folder / f"{name}.jsonl").read_text(encoding="utf-8-sig").splitlines() for name in TRIALS}
    return {
        **load(folder / "run.json"),
        "environment": load(folder / "environment.json"),
        "trials": {name: [json.loads(line) for line in rows] for name, rows in lines.items()},
    }


def timer_identity(folder):
    """The sources and not the program, as two builds of the same sources differ."""
    files = sorted([folder / "Cargo.toml", folder / "Cargo.lock", *(folder / "src").glob("*.rs")])
    digest = hashlib.sha256()
    for file in files:
        # Git gives Windows other line ends.
        content = file.read_bytes().replace(b"\r\n", b"\n")
        digest.update(f"{file.relative_to(folder).as_posix()} {len(content)}\n".encode() + content)
    return digest.hexdigest()


# ------------------------------------------------------------------------------------------ judging


def rows_of(run, name, count):
    rows = run["trials"][name]
    require([row["run"] for row in rows] == list(range(count)), f"{name}: expected {count} trials in order")
    return rows


def times(run, name, count, programs):
    rows = rows_of(run, name, count)
    for row in rows:
        label = f"{name} {row['run']}"
        positive(row["drawn_ms"], label)
        require(row["top"].split("/")[0].lower() in programs, f"{label}: timed a window of {row['top']}")
        require(row["escapes"] is not None, f"{label}: the list did not close")
        # A search may leave a single row.
        require(name == "search" or row["detail"] >= LEAST_DETAIL, f"{label}: the list looks empty")
    return [row["drawn_ms"] for row in rows]


def memory(run, name, count):
    rows = rows_of(run, name, count)
    require(all(row["processes"] > 0 for row in rows), f"{name}: the tool was gone")
    return statistics.median(positive(row["mib"], name) for row in rows)


def measure(run, *, floor_program="clept-bench.exe"):
    """Checks the evidence of one run and works out its metrics."""
    require(run["schema"] == 1, "another schema")
    plan = run["plan"]
    require(plan == PLAN, f"another plan: {plan}")
    require(all(row["passed"] for row in rows_of(run, "selftest", SELFTESTS)), "the timer failed its own test")
    times(run, "floor", plan["opens"], {floor_program})
    fill, = run["trials"]["fill"]
    require(fill["copied"] == run["count"] and fill["gap_ms"] == plan["gap_ms"], "the clips were not all copied")
    require(run["items"] >= run["count"], "the limit of the tool is below the number of clips")
    require(all(row["found"] for row in rows_of(run, "recall", RECALLS)), "the tool does not hold all of the clips")

    files = run["installed"]
    require(files and len({file["path"] for file in files}) == len(files), "the list of installed files is broken")
    programs = {name.lower() for name in run["processes"]}
    first, *later = times(run, "open", plan["opens"], programs)
    return {
        "open_first_ms": first,
        "open_ms": statistics.median(later),
        "search_ms": statistics.median(times(run, "search", plan["searches"], programs)),
        "idle_mib": memory(run, "idle", plan["idle"]),
        "used_mib": memory(run, "used", plan["used"]),
        "download_bytes": positive(run["package"]["bytes"], "download"),
        "installed_bytes": positive(sum(file["bytes"] for file in files), "installed"),
    }


def machine_of(run):
    """The parts of a machine that change the numbers. Only runs with the same parts are compared."""
    environment = run["environment"]
    windows, cpu = environment["os"], environment["cpu"]
    return {
        "place": environment["place"],
        "processor": f"{cpu['name']}, {cpu['logical']} logical",
        # Windows keeps a few KiB more or less for itself at each start.
        "memory": f"{round(environment['memory'] / 2**30)} GiB",
        # Not the revision. GitHub updates it every few weeks, so the report only names another one.
        "Windows": f"{windows['caption']} {windows['version']}",
        "graphics": [card["name"] for card in environment["gpu"]],
        "display": environment["display"],
        "timer": environment["timer"]["sources_sha256"],
    }


def sets_of(runs):
    """The runs that belong together: one kind of machine and one number of clips."""
    sets = {}
    for run in runs:
        sets.setdefault((json.dumps(machine_of(run)), run["count"]), []).append(run)
    return sets


def is_pinned(run, roster):
    tool = roster["tools"][run["tool"]]
    if run["environment"]["place"] == "laptop":
        tool = tool | tool.get("laptop", {})
    return run["tool"] == roster["own"] or (run["package"]["sha256"], run["version"]) == (tool["sha256"], tool["version"])


def measure_set(runs, place, tools, roster):
    """The metrics by tool. A tool that was measured on several machines of one kind gets the median of them."""
    by_tool = {}
    for run in runs:
        require(run["environment"]["place"] == place, f"{run['tool']}: not measured on the {place} machine")
        require(is_pinned(run, roster), f"{run['tool']}: measured another version than the pinned one")
        by_tool.setdefault(run["tool"], []).append(measure(run))
    require(set(by_tool) == set(tools), f"{runs[0]['count']} clips: expected {sorted(tools)}, found {sorted(by_tool)}")
    return {
        name: {metric: statistics.median(one[metric] for one in measured) for metric in METRICS}
        for name, measured in by_tool.items()
    }


def rivals_of(baseline, roster):
    require(baseline["schema"] == 1, "another schema of the baseline")
    rivals = set(roster["tools"]) - {roster["own"]}
    return {key: measure_set(runs, "github", rivals, roster) for key, runs in sets_of(baseline["runs"]).items()}


def covered(baseline, roster, count, processor, windows, timer):
    """Skip a costly install only for a complete set. Comparisons still require the full machine identity."""
    rivals = set(roster["tools"]) - {roster["own"]}
    for (key, clips), runs in sets_of(baseline["runs"]).items():
        machine = json.loads(key)
        if (clips, machine["processor"], machine["Windows"], machine["timer"]) != (count, processor, windows, timer):
            continue
        if {run["tool"] for run in runs} == rivals and all(is_pinned(run, roster) for run in runs):
            measure_set(runs, "github", rivals, roster)
            return True
    return False


def merge(baseline, runs, roster):
    """New sets replace those of the same kind of machine. Sets of an old timer or an old rival go."""
    timers = {machine_of(run)["timer"] for run in runs}
    require(len(timers) == 1, "the runs have different timers")
    kept = {
        key: stored for key, stored in sets_of(baseline["runs"]).items()
        if all(machine_of(run)["timer"] in timers and is_pinned(run, roster) for run in stored)
    }
    merged = {"schema": 1, "runs": [run for stored in (kept | sets_of(runs)).values() for run in stored]}
    rivals_of(merged, roster)
    return merged


def why_not_compared(machine, count, keys):
    """There is no set for this machine. Says what the closest one has that is different."""
    measure_them = "Start `bench` with `rivals` to measure them"
    if not keys:
        return f"There is no baseline of the rivals yet. {measure_them}."
    stored = [(json.loads(key), clips) for key, clips in keys]
    same = [(other, clips) for other, clips in stored if other["processor"] == machine["processor"]]
    if not same:
        known = "; ".join(sorted({other["processor"] for other, _ in stored}))
        return f"The rivals were never measured on this processor, {machine['processor']}. The baseline has: {known}. " \
            "Run this job again to get another machine, or start `bench` with `rivals` to measure them on more."
    apart = min(([part for part in machine if machine[part] != other[part]] for other, _ in same), key=len)
    if apart:
        return f"The rivals were measured on this processor, but with another {' and another '.join(apart)}. {measure_them} again."
    return f"The rivals were measured on this kind of machine, but not with {count:,} clips. {measure_them} with that too."


def rank(metrics, rivals, roster):
    rows = []
    for metric, value in metrics.items():
        row = {"metric": metric, "value": value}
        if rivals:
            best, name = min((measured[metric], name) for name, measured in rivals.items())
            row |= {"best": best, "rival": roster["tools"][name]["name"], "passed": value < best}
        rows.append(row)
    return rows


def check(run, baseline, roster, commit):
    """One row for each metric. Clept passes one only when it beats the best rival on the same kind of machine."""
    require(run["tool"] == roster["own"], f"{run['tool']} is not {roster['own']}")
    require(run["environment"]["place"] == "github", "only a machine of GitHub counts here")
    require(run["commit"] == commit, f"measured {run['commit']} instead of {commit}")
    metrics = measure(run)
    sets = rivals_of(baseline, roster)
    machine, count = machine_of(run), run["count"]
    key = (json.dumps(machine), count)
    rivals = sets.get(key)
    rows = rank(metrics, rivals, roster)
    revisions = {one["environment"]["os"]["revision"] for one in sets_of(baseline["runs"]).get(key, [])}
    return {
        "commit": commit,
        "count": count,
        "machine": machine,
        "blocking": BLOCKING,
        "passed": bool(rivals) and all(row["passed"] for row in rows),
        "not_compared": None if rivals else why_not_compared(machine, count, list(sets)),
        "not_measured": sorted(clips for other, clips in sets if other == key[0] and clips != count),
        "other_revisions": sorted(revisions - {run["environment"]["os"]["revision"]}),
        "rows": rows,
    }


def exit_code(report):
    return 1 if report["blocking"] and not report["passed"] else 0


# ------------------------------------------------------------------------------------------ printing


def number(metric, value):
    return f"{value:,.0f}" if metric.endswith("bytes") else f"{value:,.1f}"


def verdict_of(report):
    """One line for the top of the report and for the list of checks on GitHub."""
    if report["not_compared"]:
        return f"NOT COMPARED. {report['not_compared']}"
    lost = [
        f"{METRICS[row['metric']]} {number(row['metric'], row['value'])} against {number(row['metric'], row['best'])} of {row['rival']}"
        for row in report["rows"] if not row["passed"]
    ]
    if not lost:
        return "Clept beats every rival in every metric."
    return f"Clept does not win {len(lost)} of {len(report['rows'])} metrics: {'; '.join(lost)}."


def as_markdown(report):
    lines = [f"### Clept with {report['count']:,} clips", "", f"**{verdict_of(report)}**", ""]
    if not report["blocking"]:
        would = "pass" if report["passed"] else "fail"
        lines += [f"With `BLOCKING` on in `bench/gate.py` this check would {would}. It is off, so the check only reports.", ""]
    lines += ["| Metric | Clept | Best rival | |", "|---|---:|---:|---|"]
    for row in report["rows"]:
        metric = row["metric"]
        best, verdict = "not compared", ""
        if "best" in row:
            best = f"{number(metric, row['best'])} ({row['rival']})"
            verdict = "better" if row["passed"] else "**not better**"
        lines.append(f"| {METRICS[metric]} | {number(metric, row['value'])} | {best} | {verdict} |")
    lines += ["", ", ".join(report["machine"][part] for part in ("processor", "memory", "Windows")) + "."]
    lines += [f"The rivals were also measured with {count:,} clips. This run was not." for count in report["not_measured"]]
    if report["other_revisions"]:
        lines.append(f"The rivals ran on another revision of Windows: {', '.join(map(str, report['other_revisions']))}.")
    return "\n".join(lines) + "\n"


def as_table(runs):
    """Every run in a line, by kind of machine. Shows how far apart two machines of one kind are."""
    lines = []
    for (key, count), members in sorted(sets_of(runs).items()):
        machine = json.loads(key)
        # The laptop has another package of Ditto, and a size does not depend on the machine.
        metrics = [name for name in METRICS if machine["place"] == "github" or not name.endswith("bytes")]
        lines += [f"### {count:,} clips, {machine['processor']}, {machine['memory']}, {machine['Windows']}", ""]
        lines.append("| Tool | " + " | ".join(METRICS[name] for name in metrics) + " | Floor, median of 21 presses, ms |")
        lines.append("|---|" + "---:|" * (len(metrics) + 1))
        for run in sorted(members, key=lambda run: run["tool"]):
            measured = measure(run)
            floor = statistics.median(row["drawn_ms"] for row in run["trials"]["floor"])
            cells = [run["tool"], *(number(name, measured[name]) for name in metrics), f"{floor:.1f}"]
            lines.append(f"| {' | '.join(cells)} |")
        lines.append("")
    return "\n".join(lines)


def publish(text):
    print(text)
    if "GITHUB_STEP_SUMMARY" in os.environ:
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as stream:
            stream.write(text + "\n")


def store(path, content):
    with gzip.open(path, "wt", encoding="utf-8") as stream:
        json.dump(content, stream)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("show", "baseline", "check", "laptop", "timer", "covered"))
    parser.add_argument("paths", type=Path, nargs="+")
    parser.add_argument("--commit")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    if args.command == "timer":
        print(timer_identity(args.paths[0]))
        return 0
    try:
        roster = load(TOOLS)
        baseline = load(BASELINE) if BASELINE.exists() else {"schema": 1, "runs": []}
        if args.command == "covered":
            print(json.dumps(covered(baseline, roster, **load(args.paths[0]))))
            return 0
        runs = [read_run(folder) for folder in args.paths]
        if args.command == "check":
            run, = runs
            report = check(run, baseline, roster, args.commit)
        else:
            table = as_table(runs)
            if args.command == "baseline":
                store(BASELINE, merge(baseline, runs, roster))
            if args.command == "laptop":
                require(len(sets_of(runs)) == 1, "the runs are not from one machine with one length of history")
                require(len(runs) == len(roster["tools"]), "each tool has to be there once")
                measure_set(runs, "laptop", roster["tools"], roster)
                store(LAPTOP, {"schema": 1, "runs": runs})
            publish(table)
            return 0
    except (ValueError, KeyError, TypeError, OSError) as error:
        print(f"Not a valid measurement: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    publish(as_markdown(report))
    if "GITHUB_ACTIONS" in os.environ and not report["passed"]:
        print(f"::{'error' if report['blocking'] else 'warning'} title=Benchmark::{verdict_of(report)}")
    if args.report:
        args.report.write_text(json.dumps(report, indent=2) + "\n")
    return exit_code(report)


if __name__ == "__main__":
    raise SystemExit(main())
