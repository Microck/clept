"""usage: judge.py <evidence folder>. Exit code 0 PASS, 1 FAIL, 2 INCOMPLETE. contract.md has the rules."""
import json, pathlib, re, sys

ITEM_MAX = 50_000_000
PIXELS = 40 + 3840 * 2160 * 4  # The DIB: its head, then four bytes a pixel.
BASE, B = "d59468f28efa171bc0bf4d862ddcb6b0bbe06f20", "6d6a7913e92bce15cf369bafdc989203c48030be"
TREES = [f"{BASE}  base", f"{B}  b", f"{BASE}  base again", f"{BASE}  base after the build", f"{B}  b to build", f"{B}  b after the build", f"{BASE}  base for the test"]
PROGRAMS = ["base/clept-window.exe", "base/clept.exe", "b/clept-window.exe", "b/clept.exe", "native.exe"]
# Of flat.png and dense.png in the earlier Linux runs. Told, not asked for.
LINUX = ["153a045d2c0c9abb456dbb9aba877db2ec8771b1d3c3944f6254996bc47ada29", "99b5c92c132871ca8577a99d630023e1b2bfa404682188ef6ba8f43ced574075"]
# What Clept has to put there, in this order: the numbers of Windows' own formats, the names of others.
PLACED = {"alpha": ["PNG", "8"], "cut": ["PNG"], "files": ["15"], "rich": ["13", "HTML Format", "Rich Text Format"], "plain": ["13"], "flat": ["PNG", "8"], "dense": ["PNG", "8"]}
# How many bytes the test wrote there, or for the DIB has to find. GlobalSize may be more, never less. check/bytes.py takes them from native.rs.
LEAST = {"alpha": [95, 64], "cut": [61], "files": [80], "rich": [32, 35, 15], "plain": [32]}
# What Windows may add. "Synthesized Clipboard Formats" has CF_BITMAP, CF_PALETTE and CF_DIBV5 for CF_DIB, and CF_TEXT and
# CF_OEMTEXT for CF_UNICODETEXT. "Standard Clipboard Formats" has CF_LOCALE beside CF_TEXT. Not asked for, as they are its own.
ADDED = {"8": {"2", "9", "17"}, "13": {"1", "7", "16"}}
BUILDS, LOOKS = ("base", "b"), ("flat", "dense")
STARTS = [(pair, look, build) for pair in range(1, 9) for look in LOOKS for build in (BUILDS if pair % 2 else BUILDS[::-1])]
STEPS = ["clean", "pictures"] + [f"{s}-{b}" for b in BUILDS for s in ("own", "clips")] + [f"{p}-{l}-{b}" for p, l, b in STARTS] + ["finished"]
PLAN = [dict(step="clips", build=b, case=c) for b in BUILDS for c in ("alpha", "cut", "files", "rich", "plain")] + [dict(step="memory", build=b, look=l, pair=p) for p, l, b in STARTS]
NUMBERS, FLAGS = ("file", "n", "before", "peak_before", "peak"), ("captured", "owner", "right")

def row_of(line, plan):
    """The row, when it is the one that the plan has here."""
    def once(pairs):
        assert len({k for k, _ in pairs}) == len(pairs), "a key twice"
        return dict(pairs)
    r = json.loads(line, object_pairs_hook=once)
    numbers = NUMBERS if plan["step"] == "memory" else ()
    assert type(r) is dict and set(r) == {*plan, *numbers, *FLAGS, "formats", "sizes"}, "other keys"
    assert all(type(r[k]) is type(v) and r[k] == v for k, v in plan.items()), "not the one that belongs here"
    assert all(type(r[k]) is int and r[k] > 0 for k in numbers) and all(type(r[k]) is bool for k in FLAGS), "other types"
    assert type(r["formats"]) is list and all(type(f) is str and f for f in r["formats"]), "other formats"
    assert type(r["sizes"]) is list and all(type(s) is int and s >= 0 for s in r["sizes"]), "other sizes"
    return r

def faults_of(r, what):
    """What is wrong with what came back."""
    faults = [k for k in ("owner", "right") if not r[k]]
    placed = PLACED[what]
    rest = [f for f in r["formats"] if f not in placed]
    if [f for f in r["formats"] if f in placed] != placed or len(set(rest)) != len(rest) or not set(rest) <= set().union(*(ADDED.get(f, set()) for f in placed)):
        faults.append(f"formats {r['formats']}")
    return faults

def broken(r, what):
    """What native.rs cannot have written: it compares every byte before it says right, and has one size for each format."""
    least = LEAST.get(what) or [r["n"], PIXELS]
    if len(r["sizes"]) != len(least): return [f"sizes {r['sizes']} for {len(least)} formats"]
    if r["right"] and any(size < wanted for size, wanted in zip(r["sizes"], least)): return [f"it says right, but the sizes {r['sizes']} are below {least}"]
    return []

def judge(folder, say=print):
    folder, missing, wrong = pathlib.Path(folder), [], []
    def lines(name):
        try: text = (folder / name).read_text("utf-8")
        except (OSError, ValueError): missing.append(f"no {name}"); return []
        if text and not text.endswith("\n"): missing.append(f"{name} is cut")
        return text.splitlines()
    def hashes(name, names):
        found = [re.fullmatch(r"([0-9a-f]{64}) [ *](.+)", line) for line in lines(name)]
        if not all(found) or [m[2] for m in found] != names: missing.append(f"{name} does not have the hash of each file, once"); return None
        return [m[1] for m in found]

    steps = lines("steps.txt")
    if steps != [f"{s} 0" for s in STEPS]: missing.append(f"steps: {len(steps)} of {len(STEPS)}, the last is {steps[-1:]}")
    bad = [s for s in steps if not s.endswith(" 0")]
    for s in bad:
        if re.fullmatch(r".*-b \d+", s): missing.append(f"ENDED IN B: {s}. Its log has to be read before anything is said about B")
    if (folder / "stopped.txt").exists(): missing.extend(lines("stopped.txt"))
    if lines("trees.txt") != TREES: missing.append("trees.txt has other trees")
    free = lines("free-kib.txt")
    if len(free) != 1 or not re.fullmatch(r"[0-9]{1,18}", free[0]) or int(free[0]) < 4_000_000: missing.append(f"free memory: {free}")
    built, before, after = (hashes(name, PROGRAMS) for name in ("programs.sha256", "before.sha256", "after.sha256"))
    if not built == before == after: missing.append("the programs are not the same from the build to the end")
    if built and (built[0] != built[2] or built[1] == built[3] or len(set(built)) != 4): missing.append("the programs: one window for both, and two tray programs")
    pictures, later = (hashes(name, ["flat.png", "dense.png"]) for name in ("pictures-before.sha256", "pictures-after.sha256"))
    if pictures != later or pictures and pictures[0] == pictures[1]: missing.append("the pictures changed, or are one")

    # A bad row does not hide the others: what came before the end of a run is still looked at.
    written, rows = lines("rows.jsonl"), {}
    if len(written) != len(PLAN): missing.append(f"rows: {len(written)} of {len(PLAN)}")
    for i, (line, plan) in enumerate(zip(written, PLAN)):
        try: rows[i] = row_of(line, plan)
        except (AssertionError, ValueError, RecursionError) as why: missing.append(f"row {i + 1}: {why}")
    base_wrong, good = set(), 0
    for r in sorted(rows.values(), key=lambda r: r["build"] == "b"):
        what = r.get("case") or r["look"]
        name = " ".join(str(r[k]) for k in ("build", "case", "look", "pair") if k in r)
        # Not taken in: the copy failed, which is before the change in B. And `base` is the ruler.
        faults, odd = faults_of(r, what), broken(r, what)
        missing.extend(f"{name}: {o}" for o in odd)
        if not r["captured"]: missing.append(f"{name}: not taken in")
        elif faults and r["build"] == "base": missing.append(f"{name}: {', '.join(faults)}"); base_wrong.add(what)
        elif faults and what in base_wrong: missing.append(f"{name}: {', '.join(faults)}, and base is wrong there too")
        elif faults: wrong.append(f"{name}: {', '.join(faults)}")
        elif not odd: good += 1
        if r["step"] == "memory":
            if r["n"] < r["file"] or r["n"] > ITEM_MAX: missing.append(f"{name}: N is {r['n']}, the file has {r['file']}")
            if not r["before"] <= r["peak_before"] <= r["peak"]: missing.append(f"{name}: a highest value fell")
            if r["build"] == "base" and r["peak"] == r["peak_before"]: missing.append(f"{name}: the put-back does not show")
    # Each start of B beside the start of base that belongs to it.
    beside = {tuple(r.get(k) for k in ("build", "case", "look", "pair")): r for r in rows.values()}
    for (build, *rest), r in beside.items():
        other = beside.get(("base", *rest))
        if build == "b" and other:
            name = " ".join(str(k) for k in rest if k)
            if r["formats"] != other["formats"]: wrong.append(f"{name}: formats {other['formats']} in base and {r['formats']} in b")
            # Windows may give more than was asked for, so this alone does not say that B is wrong. When its bytes are, that is told above.
            if r["sizes"] != other["sizes"] and r["right"] and other["right"]: missing.append(f"{name}: sizes {other['sizes']} in base and {r['sizes']} in b")
    for look in LOOKS:
        if len({(r["n"], r["file"]) for r in rows.values() if r.get("look") == look}) > 1: missing.append(f"{look}: more than one N")

    say(f"counts: {len(steps)} of {len(STEPS)} steps, {len(bad)} ended with an error; {len(rows)} of {len(PLAN)} rows can be read, {good} are right; {len(wrong)} times wrong in B alone")
    if pictures: say("pictures: the same files as in the earlier Linux runs:", pictures == LINUX)
    verdict = "INCOMPLETE" if missing else "FAIL" if wrong else None
    for look in LOOKS:
        pairs = [(beside.get(("base", None, look, p)), beside.get(("b", None, look, p))) for p in range(1, 9)]
        for p, pair in enumerate(pairs, 1):
            for r in filter(None, pair): say(f"  {look} pair {p} {r['build']}: before {r['before']}, highest before {r['peak_before']}, highest {r['peak']}, growth {r['peak'] - r['before']}")
        if missing: continue
        n = pairs[0][0]["n"]
        saved = [(base["peak"] - base["before"]) - (b["peak"] - b["before"]) for base, b in pairs]
        hidden = sum(b["peak"] == b["peak_before"] for _, b in pairs)
        twice = sum(sorted(saved)[3:5])  # Twice the median, to stay with whole numbers.
        say(f"{look}: N {n}; saved {saved}; median {twice / 2:.0f}, {twice / 2 / n:.2f} N; b hidden by the opening in {hidden}")
        if look == "dense" and not verdict: verdict = "PASS" if twice >= n else "INCOMPLETE" if hidden else "FAIL"
    for line in wrong: say("WRONG IN B:", line)
    for line in missing: say("MISSING:", line)
    if missing and wrong: say("The run is not whole, so this is no verdict on B. But B was wrong where base was not, see above")
    return verdict

if __name__ == "__main__":
    verdict = judge(sys.argv[1]); print("VERDICT:", verdict)
    sys.exit({"PASS": 0, "FAIL": 1, "INCOMPLETE": 2}[verdict])
