"""Compare complete desktop runs and store checked rival trials by machine and history length."""

import gzip
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate

HERE = Path(__file__).parent
BASELINE = HERE / "baseline.json.gz"


def measured(run, name, machine, count):
    gate.require(run["environment"] == machine, f"{name}: different machine or timer")
    gate.require(run["tool"] == name and run["count"] == count, f"{name}: wrong tool or length")
    fill, = run["trials"]["fill"]
    gate.require(gate.PLAN["gap_ms"] <= fill["shortest_ms"] <= fill["longest_ms"],
                 f"{name}: clipboard writes too close together")
    if name == "clept":
        gate.require(run.get("saved") == count, f"Clept kept {run.get('saved')} of {count} copies")
    return gate.measure(run, floor_program="clept-bench")


def field(runs, machine, count, pins):
    gate.require(sorted(run["tool"] for run in runs) == sorted(pins), "Incomplete or repeated rival field")
    scores = {}
    for run in runs:
        name = run["tool"]
        pin = pins[name]
        gate.require((run["version"], run["package"]["sha256"]) == (pin["version"], pin["sha256"]),
                     f"{name}: unexpected version or package")
        scores[name] = measured(run, name, machine, count)
    return scores


def stored():
    return gate.load(BASELINE) if BASELINE.exists() else []


def previous(machine, count, pins):
    for group in stored():
        if group["machine"] == machine and group["count"] == count and group["pins"] == pins:
            return field(group["runs"], machine, count, pins)
    return None


def compare(folder, count, pins):
    own = gate.read_run(folder / "clept")
    machine = own["environment"]
    build = gate.load(folder / "build.json")
    gate.require(build["target"] == machine["target"] and own["commit"] == build["head_sha"], "Different Clept build")
    score = measured(own, "clept", machine, count)
    if any((folder / name).is_dir() for name in pins):
        rivals = field([gate.read_run(folder / name) for name in pins], machine, count, pins)
    else:
        rivals = previous(machine, count, pins)
    rows = gate.rank(score, rivals, gate.load(gate.TOOLS))
    passed = bool(rivals) and all(row["passed"] for row in rows)
    report = {"commit": own["commit"], "machine": machine, "count": count, "rows": rows, "passed": passed,
              "blocking": gate.BLOCKING, "not_compared": None if rivals else "No matching native baseline."}
    (folder / "gate-report.json").write_text(json.dumps(report, indent=2))
    print(gate.verdict_of(report))
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        print(f"### {machine['target']} with {count:,} clips on {machine['cpu']}\n", file=out)
        print(gate.verdict_of(report), file=out)
        print("\n| Metric | Clept | Best rival |\n|---|---:|---:|", file=out)
        for row in rows:
            metric = row["metric"]
            best = f"{gate.number(metric, row['best'])} ({row['rival']})" if rivals else "not compared"
            print(f"| {gate.METRICS[metric]} | {gate.number(metric, row['value'])} | {best} |", file=out)
        print("\nOnly the native field on this worker counts. GitHub timings do not establish GPU performance.", file=out)
    return gate.exit_code(report)


def record(folders):
    groups = stored()
    for folder in folders:
        target = gate.load(folder / "build.json")["target"]
        pins = gate.load(HERE / "tools.json")[target]
        runs = [gate.read_run(folder / name) for name in pins]
        machine, count = runs[0]["environment"], runs[0]["count"]
        gate.require(machine["target"] == target, "Wrong target")
        print(target, count, field(runs, machine, count, pins))
        groups = [g for g in groups if (g["machine"], g["count"]) != (machine, count)]
        groups.append({"machine": machine, "count": count, "pins": pins, "runs": runs})
    BASELINE.write_bytes(gzip.compress(json.dumps(groups, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("Pass reviewed desktop artifact folders to record their native rival baselines.")
    record([Path(arg) for arg in sys.argv[1:]])
