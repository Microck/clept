"""usage: judge.py <evidence folder>. Exit code 0 PASS, 1 FAIL, 2 INCOMPLETE. contract.md has the rules, and addendum.md the stricter ones."""
import hashlib, json, pathlib, re, sys

SHIPPED, OLD, NEW = "d59468f28efa171bc0bf4d862ddcb6b0bbe06f20", "18053e82965e96465aa4086b712fc348eaf4ea87", "c23e05f8d1b787077ec44460a036ceea0f6c6682"
OLD_TEST, NEW_TEST = "a37517c84f30b08e2f05ff588d08e1c91c5707f1", "9d36b7865b9c07ad4cb85796ca208c929d9db187"
TREES = [f"{SHIPPED}  shipped", f"{OLD}  old", f"{NEW}  new", f"{OLD}  old again", f"{OLD}  old after the build", f"{NEW}  new to build", f"{NEW}  new after the build",
         f"{NEW_TEST}  new, test", f"{OLD_TEST}  old, test", f"{OLD_TEST}  old, test, after the build"]
EXITS = [f"{name} 0" for name in ("product-old", "product-new", "clippy-new", "tests-new", "clippy-new-test", "test-program")]
PROGRAMS = [f"{b}/{p}.exe" for p in ("clept-window", "clept") for b in ("old", "new", "same")] + ["native.exe"]
PICTURES = ["flat.png", "dense.png", "gray.png", "big.png", "broken.png"]
# Of flat.png and dense.png in the earlier runs. Told, not asked for.
EARLIER = ["153a045d2c0c9abb456dbb9aba877db2ec8771b1d3c3944f6254996bc47ada29", "99b5c92c132871ca8577a99d630023e1b2bfa404682188ef6ba8f43ced574075"]
ITEM_MAX, MB = 50_000_000, 1_000_000
SCREEN, HUGE = 3840 * 2160 * 4, 400_000_000  # D of the 4K pictures and of the 100 MP ones.
# How the pinned nightly ends a refused Vec with panic=immediate-abort: an illegal instruction. Any other panic ends so too.
NO_MEMORY = {0xC000001D}
HEADROOM = ITEM_MAX  # What was refused is larger than what was left below the limit, and no stored item is.
STEP_MS, WAIT_MS = 180_000, 15_000  # run.sh ends a step then, and native.rs a wait.
MORE = 65_536  # GlobalSize may be more than was asked for. A bound against made-up numbers.
STILL = 1 << 20  # What still() in native.rs lets the commit move by. The first block is 40 bytes above HUGE // 2, so without this a tray that gave back a page or two would not count.
ENDED = {7, 8}  # JOB_OBJECT_MSG_EXIT_PROCESS and ABNORMAL_EXIT_PROCESS. 4 is ACTIVE_PROCESS_ZERO, without an ID.
OVER_LIMIT, HOLDS = 9, 8  # JOB_OBJECT_MSG_PROCESS_MEMORY_LIMIT, and native.rs.

# Formats in the order in which Clept has to put them there, by number or name, and the least bytes of each.
PNG_DIB = lambda least, pixels: (["PNG", "8"], [least, 40 + pixels])
CLIPS = {"alpha": PNG_DIB(95, 24), "cut": (["PNG"], [61]), "files": (["15"], [80]),
         "rich": (["13", "HTML Format", "Rich Text Format"], [32, 35, 15]), "plain": (["13"], [32])}
# With the number of pixels. 57 bytes is a PNG without any data.
KINDS = {k: PNG_DIB(57, 4 * n) for k, n in {"rgb": 3, "rgba": 4, "rgb16": 1, "rgb-clear": 2, "palette": 3, "palette-alpha": 3, "gray": 9, "gray-interlaced": 9,
         "gray-alpha": 2, "gray16-alpha": 1, "gray1": 9, "gray2": 5, "gray4": 3, "gray-clear": 2, "animated": 3}.items()}
LOOKS = {"flat": PNG_DIB(57, SCREEN), "dense": PNG_DIB(57, SCREEN), "gray": PNG_DIB(57, SCREEN), "big": PNG_DIB(57, HUGE), "broken": (["PNG"], [57]),
         "text": (["13"], [24]), "noise": PNG_DIB(57, SCREEN)}
# What Windows may add. "Synthesized Clipboard Formats" has CF_BITMAP, CF_PALETTE and CF_DIBV5 for CF_DIB, and CF_TEXT and
# CF_OEMTEXT for CF_UNICODETEXT. "Standard Clipboard Formats" has CF_LOCALE beside CF_TEXT. Not asked for, as they are its own.
ADDED = {"8": {"2", "9", "17"}, "13": {"1", "7", "16"}}

BUILDS, LIMITS = ("old", "new"), (150_000_000, 300_000_000)
STARTS = [(pair, look, build) for pair in range(1, 9) for look in LOOKS
          for build in (("old", "same" if look == "noise" else "new")[::1 if pair % 2 else -1])]
STEPS = (["clean 0", "pictures 0"] + [f"{s}-{b} 0" for b in BUILDS for s in ("own", "clips", "kinds")] + ["big-put 0", "big-read 0"]
         + [f"refusal-{l}-{b} 0" for l in LIMITS for b in BUILDS] + ["own-refusal-old 101", "own-refusal-new 0"] + [f"busy-{b} 0" for b in BUILDS]
         + [f"{p}-{l}-{b} 0" for p, l, b in STARTS] + ["finished 0"])
PLAN = ([dict(step=s, build=b, case=c) for b in BUILDS for s, cases in (("clips", CLIPS), ("kinds", KINDS)) for c in cases] + [dict(step="big-put"), dict(step="big-read")]
        + [dict(step="refusal", build=b, limit=l) for l in LIMITS for b in BUILDS] + [dict(step="busy", build=b) for b in BUILDS]
        + [dict(step="memory", build=b, look=l, pair=p) for p, l, b in STARTS])

# Width, height, depth and colour in the head of each picture, as native.rs writes them.
HEADS = {"flat": (3840, 2160, 8, 2), "dense": (3840, 2160, 8, 2), "gray": (3840, 2160, 8, 4), "big": (10_000, 10_000, 1, 0), "broken": (10_000, 10_000, 8, 4)}
TEXT_BYTES = len("A few words")
SUMS = {}

def fnv(data):
    """As sum() in native.rs. Each picture is worked out once."""
    key = hashlib.sha256(data).digest()
    if key not in SUMS:
        total = 0xCBF29CE484222325
        for byte in data: total = (total ^ byte) * 0x100000001B3 & 0xFFFFFFFFFFFFFFFF
        SUMS[key] = f"{total:016x}"
    return SUMS[key]

def head(data): return data[:16] == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" and (*(int.from_bytes(data[at:at + 4], "big") for at in (16, 20)), *data[24:26])

def number(v): return type(v) is int and v >= 0
def flag(v): return type(v) is bool
def list_of(what): return lambda v: type(v) is list and all(what(x) for x in v)
def word(v): return type(v) is str and v != ""
def total(v): return type(v) is str and re.fullmatch("[0-9a-f]{16}", v) is not None
def message(v): return list_of(number)(v) and len(v) == 3
PUT = dict(owner=flag, right=flag, formats=list_of(word), sizes=list_of(number), sums=list_of(total))
KEYS = {
    "clips": dict(captured=flag, **PUT), "kinds": dict(captured=flag, **PUT),
    "big-put": dict(bytes=number, emptied=flag, made=flag, locked=flag, taken=flag, error=number), "big-read": dict(right=flag, formats=list_of(word), size=number, sum=total),
    "refusal": dict(captured=flag, outcome=lambda v: v in ("alert", "ended", "neither"), early=list_of(message), late=list_of(message), job_before=list_of(number), job_after=list_of(number),
                    **dict.fromkeys(("n", "tray", "picker", "code", "ms", "before", "peak_before", "peak", "job_peak", "after", "alerts"), number),
                    **dict.fromkeys(("same_number", "same_bytes", "empty_field", "same_order", "alive", "restored", "moved", "pasted"), flag)),
    "busy": dict(captured=flag, said=number, commits=list_of(number), untouched=flag, **PUT),
    "memory": dict(captured=flag, **dict.fromkeys(("file", "n", "before", "peak_before", "peak", "after", "ms"), number), **PUT),
}

def row_of(line, plan):
    """The row, when it is the one that the plan has here."""
    def once(pairs):
        assert len({k for k, _ in pairs}) == len(pairs), "a key twice"
        return dict(pairs)
    r, keys = json.loads(line, object_pairs_hook=once), KEYS[plan["step"]]
    assert type(r) is dict and set(r) == {*plan, *keys}, "other keys"
    assert all(type(r[k]) is type(v) and r[k] == v for k, v in plan.items()), "not the one that belongs here"
    assert all(ok(r[k]) for k, ok in keys.items()), "other types"
    return r

def faults_of(r, wanted):
    """What is wrong with what came back."""
    placed, _ = wanted
    faults = [k for k in ("owner", "right") if not r[k]]
    rest = [f for f in r["formats"] if f not in placed]
    if [f for f in r["formats"] if f in placed] != placed or len(set(rest)) != len(rest) or not set(rest) <= set().union(*(ADDED.get(f, set()) for f in placed)):
        faults.append(f"formats {r['formats']}")
    return faults

def broken(r, wanted):
    """What native.rs cannot have written: it compares every byte before it says right, and has one size and one sum for each format."""
    placed, least = wanted
    if not len(r["sizes"]) == len(r["sums"]) == len(least): return [f"sizes {r['sizes']} and sums {r['sums']} for {len(least)} formats"]
    if r["right"] and any(size < wanted for size, wanted in zip(r["sizes"], least)): return [f"it says right, but the sizes {r['sizes']} are below {least}"]
    if r["right"] and [f for f in r["formats"] if f in placed] != placed: return [f"it says right, but the formats are {r['formats']}"]
    return []

def odd_commits(r, free):
    """A number that no process on that machine can have had."""
    return [f"{k} is {v}, and only {free} bytes were free at the start" for k in ("before", "peak_before", "peak", "job_peak", "after", "commits") if k in r
            for v in (r[k] if type(r[k]) is list else [r[k]]) if v > free]

def odd_refusal(r):
    """What native_refusal cannot have written, whatever Clept did. addendum.md has each rule."""
    alive, alert, ended, why = r["alive"], r["outcome"] == "alert", r["outcome"] == "ended", []
    gone = lambda messages: any(m[0] in ENDED and m[1] == r["tray"] or m[0] == 4 for m in messages)
    for name in ("early", "late"):
        times = [m[2] for m in r[name]]
        if times != sorted(times) or any(t >= STEP_MS for t in times): why.append(f"times of the {name} messages: {times}")
    if gone(r["early"]): why.append("the tray had ended before Enter")
    if alive and gone(r["late"]): why.append("the tray lives, but Windows told of its end")
    if r["ms"] >= STEP_MS or r["outcome"] == "neither" and r["ms"] < WAIT_MS: why.append(f"{r['outcome']} after {r['ms']} ms")
    if ended and alive: why.append("it ended and lives")
    if not ended and r["code"]: why.append(f"an exit code, {r['code']:#x}, without an end")
    if alive and (not r["after"] or r["peak"] < r["peak_before"]): why.append(f"a living tray with {r['after']} afterwards, and a highest of {r['peak']} after {r['peak_before']}")
    if not alive and (r["after"] or r["peak"] and r["peak"] < r["peak_before"]): why.append(f"a tray that ended, with {r['after']} afterwards and a highest of {r['peak']} after {r['peak_before']}")
    if 2 * r["job_peak"] < r["before"]: why.append(f"the highest in the job, {r['job_peak']}, is not of a tray that had {r['before']}")
    if r["alerts"] > (2 if alert else 1): why.append(f"{r['alerts']} alerts were not counted")
    if not (alert and alive) and (r["restored"] or r["moved"] or r["pasted"]): why.append("nothing was tried without the limit, but it says that it worked")
    return why

def untested(r):
    """Why a refusal does not count, whatever Clept did."""
    tray, why = r["tray"], []
    if not r["captured"]: why.append("not taken in")
    if not tray or not r["picker"] or r["picker"] == tray: why.append(f"the picker {r['picker']} and the tray {tray} are not two processes")
    if r["job_before"] != [tray]: why.append(f"the job had {r['job_before']} and not the tray alone")
    # One that has ended may or may not be listed still.
    if r["job_after"] != [tray] and not (r["outcome"] == "ended" and r["job_after"] == []): why.append(f"the job had {r['job_after']} afterwards")
    if any(m[1] not in (0, tray) for m in r["early"] + r["late"]): why.append("Windows told of another process")
    if any(m[0] == OVER_LIMIT for m in r["early"]): why.append("Windows refused something before Enter")
    if not any(m[:2] == [OVER_LIMIT, tray] for m in r["late"]): why.append("Windows did not say that it refused the tray memory")
    low, high = (0, LIMITS[0]) if r["limit"] == LIMITS[0] else (HUGE // 2, LIMITS[1])
    # The peak of the process is of its whole life, and 0 when Windows no longer knew it.
    if not low <= r["job_peak"] < high or r["peak"] >= high or r["peak"] and r["peak"] < low:
        why.append(f"the highest commit, {r['job_peak']} in the job and {r['peak']} of the tray, is not from {low} to {high}: the refusal was not of the block meant here")
    if not 0 < r["before"] <= r["peak_before"] < r["limit"]: why.append("the commit before is not below the limit")
    if low and r["peak_before"] >= low: why.append(f"the highest before Enter, {r['peak_before']}, hides whether the first block was there")
    if r["limit"] - max(r["job_peak"], r["peak"]) < HEADROOM: why.append(f"only {r['limit'] - max(r['job_peak'], r['peak'])} below the limit, so what was refused may have been small")
    return why

def kept(r):
    """What has to be as it was, however the refusal ended."""
    return [k for k in ("same_number", "same_bytes", "empty_field", "same_order") if not r[k]]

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
    if steps != STEPS: missing.append(f"steps: {len(steps)} of {len(STEPS)}, the last is {steps[-1:]}")
    for s in steps:
        if s not in STEPS and re.fullmatch(r".*-new \d+", s): missing.append(f"ENDED IN NEW: {s}. Its log has to be read before anything is said about the candidate")
    if (folder / "stopped.txt").exists(): missing.extend(lines("stopped.txt"))
    if lines("trees.txt") != TREES: missing.append("trees.txt has other trees")
    if lines("exits.txt") != EXITS: missing.append("exits.txt has other builds or checks, or one that did not end with 0")
    free = lines("free-kib.txt")
    if len(free) != 1 or not re.fullmatch(r"[0-9]{1,18}", free[0]) or int(free[0]) < 6_000_000: missing.append(f"free memory: {free}")
    built, before, after = (hashes(name, PROGRAMS) for name in ("programs.sha256", "before.sha256", "after.sha256"))
    if not built == before == after: missing.append("the programs are not the same from the build to the end")
    if built and (len(set(built[:3])) != 1 or built[3] != built[5] or len(set(built)) != 4): missing.append("the programs: one window for all, `same` is `old`, and `new` is another")
    pictures, later = (hashes(name, PICTURES) for name in ("pictures-before.sha256", "pictures-after.sha256"))
    if pictures != later or pictures and len(set(pictures)) != len(PICTURES): missing.append("the pictures changed, or two are one")
    # The rows are held against the pictures themselves. Without one, its look has no length and no sum.
    lengths, png_sums = {"text": TEXT_BYTES}, {}
    for at, name in enumerate(PICTURES):
        look = name[:-4]
        try: data = (folder / "pictures" / name).read_bytes()
        except OSError: missing.append(f"no {name}"); continue
        if not later or hashlib.sha256(data).hexdigest() != later[at]: missing.append(f"{name} is not the one of the run")
        if head(data) != HEADS[look]: missing.append(f"{name} has another head: {head(data)}")
        lengths[look], png_sums[look] = len(data), fnv(data)
    lengths["noise"], png_sums["noise"] = lengths.get("flat"), png_sums.get("flat")
    commit_free = int(free[0]) * 1024 if len(free) == 1 and re.fullmatch(r"[0-9]{1,18}", free[0]) else None

    # A bad row does not hide the others: what came before the end of a run is still looked at.
    written, rows = lines("rows.jsonl"), []
    if len(written) != len(PLAN): missing.append(f"rows: {len(written)} of {len(PLAN)}")
    for i, (line, plan) in enumerate(zip(written, PLAN)):
        try: rows.append(row_of(line, plan))
        except (AssertionError, ValueError, RecursionError) as why: missing.append(f"row {i + 1}: {why}")
    found = {tuple(r.get(k) for k in ("step", "build", "case", "limit", "look", "pair")): r for r in rows}
    old_wrong = set()

    def blame(build, name, what, faults):
        """`old` and its copy are the ruler. What is wrong there says nothing about `new`."""
        if not faults: return
        text = f"{name}: {', '.join(faults)}"
        if build != "new": missing.append(text); old_wrong.add(what)
        elif what in old_wrong: missing.append(f"{text}, and old is wrong there too")
        else: wrong.append(text)

    # `new` last, as it is only blamed for what `old` does right.
    for r in sorted(rows, key=lambda r: r.get("build") == "new"):
        step, build = r["step"], r.get("build")
        what = " ".join(str(r[k]) for k in ("step", "case", "limit", "look") if k in r)
        name = f"{build or ''} {what} {r.get('pair', '')}".strip()
        if commit_free is not None: missing.extend(f"{name}: {odd}" for odd in odd_commits(r, commit_free))
        if step == "big-put":
            if r["bytes"] != 40 + HUGE or not all(r[k] for k in ("emptied", "made", "locked", "taken")) or r["error"]:
                missing.append(f"Windows itself does not take {r['bytes']} bytes: emptied {r['emptied']}, made {r['made']}, locked {r['locked']}, taken {r['taken']}, error {r['error']}")
            continue
        if step == "big-read":
            if not r["right"] or r["size"] < 40 + HUGE or r["formats"][:1] != ["8"]: missing.append(f"Windows itself does not give back the big bitmap: {r['formats']}, {r['size']} bytes")
            continue
        if step == "refusal":
            why = untested(r) + odd_refusal(r)
            if r["n"] != lengths.get("big"): why.append(f"N is {r['n']}, and big.png has {lengths.get('big')}")
            missing.extend(f"{name}: {w}" for w in why)
            say(f"  {name}: {r['outcome']} after {r['ms']} ms, code {r['code']:#x}, highest in the job {r['job_peak']}, before {r['before']}, after {r['after']}, tray {r['tray']}, picker {r['picker']}, messages {r['late']}")
            faults = kept(r)
            if build == "old":
                if r["outcome"] != "ended" or r["code"] not in NO_MEMORY or r["alerts"] or r["alive"]: faults.append(f"the control did not end by itself without memory: {r['outcome']}, code {r['code']:#x}, {r['alerts']} alerts")
            else:
                if r["outcome"] != "alert" or r["alerts"] != 1 or not r["alive"]: faults.append(f"{r['outcome']}, code {r['code']:#x}, {r['alerts']} alerts, alive {r['alive']}")
                elif r["after"] - r["before"] > 3 * MB: faults.append(f"keeps {r['after'] - r['before']} bytes afterwards")
                faults += [f"not {k} without the limit" for k in ("restored", "moved", "pasted") if not r[k]]
            blame(build, name, what, faults)
            continue
        wanted = CLIPS.get(r.get("case")) if step == "clips" else KINDS[r["case"]] if step == "kinds" else LOOKS["dense" if step == "busy" else r["look"]]
        # Not taken in: the copy failed, which is before the change in the candidate.
        if not r["captured"]: missing.append(f"{name}: not taken in")
        missing.extend(f"{name}: {odd}" for odd in broken(r, wanted))
        look = "dense" if step == "busy" else r.get("look")
        if look in png_sums and r["right"] and r["sums"] and r["sizes"] and (r["sums"][0] != png_sums[look] or r["sizes"][0] < (lengths[look] or 0)):
            missing.append(f"{name}: it says right, but the PNG is not that of {look}: {r['sizes'][0]} bytes, sum {r['sums'][0]}")
        faults = faults_of(r, wanted)
        if step == "busy":
            if r["said"] != HOLDS or len(r["commits"]) != HOLDS: faults.append(f"{r['said']} of {HOLDS} alerts say why")
            if r["said"] > HOLDS or len(r["commits"]) != HOLDS or not all(r["commits"]): missing.append(f"{name}: {r['said']} alerts and the commits {r['commits']} are not of {HOLDS} rounds")
            if not r["untouched"]: faults.append("touched the clipboard that another program held")
            if r["commits"] and r["commits"][-1] - r["commits"][0] > 3 * MB: faults.append(f"the commit grew: {r['commits']}")
            say(f"  {name}: commits {r['commits']}")
        blame(build, name, what, faults)
        if step == "memory":
            if r["n"] < r["file"] or not 0 < r["n"] <= ITEM_MAX: missing.append(f"{name}: N is {r['n']}, the file has {r['file']}")
            if r["file"] != lengths.get(r["look"]) or not 0 <= r["n"] - r["file"] < MORE: missing.append(f"{name}: N is {r['n']} and the file {r['file']}, but it has {lengths.get(r['look'])}")
            if r["ms"] >= STEP_MS: missing.append(f"{name}: {r['ms']} ms in a step that may take {STEP_MS}")
            if not 0 < r["before"] <= r["peak_before"] <= r["peak"] or not r["after"]: missing.append(f"{name}: a highest value fell")
            if build == "old" and r["look"] != "text" and r["peak"] == r["peak_before"]: missing.append(f"{name}: the put-back does not show")
            growth = r["peak"] - r["before"]
            if "8" in wanted[0] and 2 * growth < wanted[1][1] - 40: missing.append(f"{name}: grew by {growth}, and its bitmap alone has {wanted[1][1]}")
            if r["look"] == "broken":
                # Half way between one block and a grown one. The contract's 400,000,000 is above it.
                between = 3 * HUGE // 4
                if growth < HUGE // 2 - STILL or build == "old" and growth >= between: missing.append(f"{name}: grew by {growth}, so the head did not ask for its first block alone")
                elif growth >= between: wrong.append(f"{name}: grew by {growth} for a picture that is no picture")

    # Each start of another build beside the start of old that belongs to it.
    for (step, build, *rest), r in found.items():
        other = found.get((step, "old", *rest))
        if build in ("new", "same") and other and "sums" in r:
            name = " ".join(str(k) for k in (build, step, *rest) if k)
            blame(build, name, name, [f"formats {other['formats']} in old and {r['formats']} here"] if r["formats"] != other["formats"] else [])
            # Windows may give more than was asked for, so another size alone does not say that the bytes are wrong. When they are, that is told above.
            if (r["sizes"], r["sums"]) != (other["sizes"], other["sums"]) and r["right"] and other["right"]: missing.append(f"{name}: sizes {r['sizes']} and sums {r['sums']}, in old {other['sizes']} and {other['sums']}")
    for look in LOOKS:
        if len({(r["n"], r["file"], *r["sums"]) for r in rows if r.get("look") == look and r["right"]}) > 1: missing.append(f"{look}: more than one N or sum")
    huge = {r["sums"][1] for r in rows if r.get("look") == "big" and r["right"] and len(r["sums"]) == 2} | {r["sum"] for r in rows if r["step"] == "big-read" and r["right"]}
    if len(huge) > 1: missing.append("the big bitmap of Clept and that of the test have other sums")

    say(f"counts: {len(steps)} of {len(STEPS)} steps, {len(rows)} of {len(PLAN)} rows can be read")
    if pictures: say("pictures: flat and dense are the files of the earlier runs:", pictures[:2] == EARLIER)
    for look in LOOKS:
        other = "same" if look == "noise" else "new"
        pairs = [(found.get(("memory", "old", None, None, look, p)), found.get(("memory", other, None, None, look, p))) for p in range(1, 9)]
        for p, pair in enumerate(pairs, 1):
            for r in filter(None, pair): say(f"  {look} pair {p} {r['build']}: before {r['before']}, highest before {r['peak_before']}, highest {r['peak']}, growth {r['peak'] - r['before']}, after {r['after']}, {r['ms']} ms")
        if not all(all(pair) for pair in pairs): missing.append(f"{look}: not 8 pairs"); continue
        # Twice the median, to stay with whole numbers.
        twice = lambda values: sum(sorted(values)[3:5])
        n, d = pairs[0][0]["n"], HUGE if look in ("big", "broken") else 0 if look == "text" else SCREEN
        grown = [(old["peak"] - old["before"], new["peak"] - new["before"]) for old, new in pairs]
        saved = twice(a - b for a, b in grown)
        highest = twice(b for _, b in grown)
        after = twice(new["after"] - old["after"] for old, new in pairs)
        hidden = sum(new["peak"] == new["peak_before"] for _, new in pairs)
        say(f"{look}: N {n}, D {d}; growth {twice(a for a, _ in grown) / 2:.0f} in old, {highest / 2:.0f} in {other}; saved by pair {[a - b for a, b in grown]}, median {saved / 2:.0f}; "
            f"after, against old, {after / 2:.0f}; ms {twice(old['ms'] for old, _ in pairs) / 2:.0f} in old, {twice(new['ms'] for _, new in pairs) / 2:.0f} in {other}; hidden by the opening {hidden}")
        faults = []
        if look == "flat" and saved < 60 * MB: faults.append("saves less than 30 MB")
        if look in ("dense", "gray", "big") and saved <= 0: faults.append("saves nothing")
        # 2N + 1.5D is the model, and D/4 more refutes it. All of it twice.
        if look in ("gray", "big") and 2 * highest >= 8 * n + 7 * d: faults.append(f"needs {highest / 2:.0f}, and {(8 * n + 7 * d) / 4:.0f} is too much")
        if look == "broken" and -saved >= 6 * MB: faults.append("needs 3 MB more than old, or worse")
        if look == "text" and abs(saved) > 2 * MB: faults.append("differs by more than 1 MB")
        if look == "noise":
            if abs(saved) >= 6 * MB: missing.append("noise: one program differs from itself by 3 MB or more, so the measure is too coarse")
            continue
        # The highest before Enter hides the put-back, so its growth is only an upper bound and cannot fail it.
        if hidden and faults and look != "text": missing.append(f"{look}: {', '.join(faults)}, but the opening hid {hidden}"); faults = []
        if after > (2 if look == "text" else 6) * MB: faults.append(f"holds {after / 2:.0f} more than old afterwards")
        wrong.extend(f"{look}: {fault}" for fault in faults)
    for line in wrong: say("WRONG IN NEW:", line)
    for line in missing: say("MISSING:", line)
    if missing and wrong: say("The run is not whole, so this is no verdict on the candidate. But it was wrong where old was not, see above")
    return "INCOMPLETE" if missing else "FAIL" if wrong else "PASS"

if __name__ == "__main__":
    verdict = judge(sys.argv[1]); print("VERDICT:", verdict)
    sys.exit({"PASS": 0, "FAIL": 1, "INCOMPLETE": 2}[verdict])
