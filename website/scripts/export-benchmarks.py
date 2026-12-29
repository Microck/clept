#!/usr/bin/env python3
"""Turn checked benchmark runs into the file behind /benchmarks/.

  export-benchmarks.py <bench folder> <baseline commit> <run id>=<artifact folder>...

The bench folder is `bench/` at the baseline commit, which can be newer than the one on main. An artifact
folder is what one job of the `bench` workflow left: Clept's trials and its gate-report.json. The rivals come
from the stored baselines, as in the gate.

The gate's own code works out every number from the trials, and its rows have to equal those of the report.
Only the fields named here are written, so no path, process number or picture gets out.
"""

import json
import sys
from pathlib import Path

DEST = Path(__file__).resolve().parents[1] / "public" / "benchmarks" / "benchmark-results.json"
PLATFORMS = {"windows": "windows-x64", "macos-arm64": "macos-arm64", "linux-x86_64": "linux-x64", "linux-aarch64": "linux-arm64"}
ORDER = list(PLATFORMS.values())
TIMES = {"floor": "floor_ms", "open": "open_ms", "search": "search_ms"}
MEMORY = {"idle": "idle_mib", "used": "used_mib"}


def result(run, metrics, name):
    return {
        "tool": name,
        "version": run.get("version"),
        "package": {key: run["package"][key] for key in ("file", "bytes", "sha256")},
        "changed_settings": run["changed"],
        "metrics": metrics,
        # The first of the 21 presses is the first press, the other 20 are the later ones.
        "trials": {
            **{key: [row["drawn_ms"] for row in run["trials"][trial]] for trial, key in TIMES.items()},
            **{key: [row["mib"] for row in run["trials"][trial]] for trial, key in MEMORY.items()},
        },
    }


def windows(gate, folder, roster):
    own = gate.read_run(folder)
    baseline = gate.load(gate.BASELINE)
    report = gate.check(own, baseline, roster, own["commit"])
    rivals = gate.sets_of(baseline["runs"]).get((json.dumps(report["machine"]), own["count"]), [])
    environment = own["environment"]
    machine = {
        "system": f"{environment['os']['caption'].removeprefix('Microsoft ')} {environment['os']['version']}",
        "processor": environment["cpu"]["name"],
        "logical_processors": environment["cpu"]["logical"],
        "memory_gib": round(environment["memory"] / 2**30),
        "graphics": [environment["display"]["adapter"]],
        "display": {key: environment["display"][key] for key in ("width", "height")},
        "timer_sources_sha256": environment["timer"]["sources_sha256"],
    }
    return "windows", own, gate.measure(own), machine, [(run, gate.measure(run)) for run in rivals], report


def desktop(gate, native, folder, roster):
    own = gate.read_run(folder / "clept")
    environment, count = own["environment"], own["count"]
    target = environment["target"]
    pins = gate.load(native.HERE / "tools.json")[target]
    score = native.measured(own, "clept", environment, count)
    rivals = next((group["runs"] for group in native.stored()
                   if (group["machine"], group["count"], group["pins"]) == (environment, count, pins)), [])
    scores = native.field(rivals, environment, count, pins) if rivals else {}
    rows = gate.rank(score, scores, roster)
    machine = {
        "system": f"macOS {environment['system']}" if target.startswith("macos") else environment["system"],
        "processor": environment["cpu"],
        "logical_processors": environment["logical"],
        "memory_gib": environment["memory_gib"],
        "graphics": environment["graphics"],
        "display": {key: environment["display"][key] for key in ("width", "height")},
        "timer_sources_sha256": environment["sources"],
    }
    return target, own, score, machine, [(run, scores[run["tool"]]) for run in rivals], {"rows": rows}


def main():
    bench, baseline_commit, *sources = sys.argv[1:]
    bench = Path(bench).resolve()
    sys.path[:0] = [str(bench), str(bench / "desktop")]
    import gate
    import report as native

    roster = gate.load(gate.TOOLS)
    setups, commits = [], set()
    for source in sources:
        run_id, folder = source.split("=", 1)
        folder = Path(folder)
        read = desktop(gate, native, folder, roster) if (folder / "clept").is_dir() else windows(gate, folder, roster)
        target, own, score, machine, rivals, checked = read
        gate.require(checked["rows"] == gate.load(folder / "gate-report.json")["rows"], f"{folder}: the report has other numbers")
        commits.add(own["commit"])
        rivals = sorted(rivals, key=lambda pair: roster["tools"][pair[0]["tool"]]["name"].lower())
        setups.append({
            "id": f"{PLATFORMS[target]}-{own['count']}" + ("" if rivals else "-not-compared"),
            "platform": PLATFORMS[target],
            "clips": own["count"],
            "compared": bool(rivals),
            "clept_run": f"https://github.com/Microck/clept/actions/runs/{int(run_id)}",
            "machine": machine,
            "comparison": [
                {"metric": row["metric"], "clept": row["value"], "best_rival": row["best"],
                 "rival": row["rival"], "clept_is_lower": row["passed"]}
                for row in checked["rows"] if rivals
            ],
            "results": [result(run, metrics, roster["tools"][run["tool"]]["name"])
                        for run, metrics in [(own, score), *rivals]],
        })
    commit, = commits
    setups.sort(key=lambda one: (not one["compared"], ORDER.index(one["platform"]), one["clips"]))
    gate.require(len({one["id"] for one in setups}) == len(setups), "two runs of one setup")
    rows = [row for one in setups for row in one["comparison"]]
    source = f"https://github.com/Microck/clept/blob/{baseline_commit}/bench"
    DEST.write_text(json.dumps({
        "schema": 1,
        "clept": {"commit": commit, "release": None, "note": "A development build, not a published release."},
        "sources": {
            "clept": f"https://github.com/Microck/clept/tree/{commit}",
            "method": f"{source}/README.md",
            "windows_rivals": f"{source}/windows/baseline.json.gz",
            "desktop_rivals": f"{source}/desktop/baseline.json.gz",
            "windows_tools": f"{source}/windows/tools.json",
            "desktop_tools": f"{source}/desktop/tools.json",
        },
        "metrics": gate.METRICS,
        "summary": {"setups_compared": sum(one["compared"] for one in setups), "comparisons": len(rows),
                    "clept_is_lower": sum(row["clept_is_lower"] for row in rows)},
        "setups": setups,
    }, indent=1) + "\n", encoding="utf-8")
    print(f"{DEST.name}: Clept is lower in {sum(row['clept_is_lower'] for row in rows)} of {len(rows)} comparisons")


if __name__ == "__main__":
    main()
