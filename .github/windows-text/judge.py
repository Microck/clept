"""usage: judge.py <folder of build.sh> <evidence folder>. Exit code 0 PASS, 1 FAIL, 2 INCOMPLETE. contract.md has the rules."""
import json, pathlib, re, sys

START, PRODUCT = "d59468f28efa171bc0bf4d862ddcb6b0bbe06f20", "c23e05f8d1b787077ec44460a036ceea0f6c6682"
BASE, B = "b083494a27d3532318507b941a51bd941e6c61a0", "21c70a251dff0d14065dbe311f23c6eaa9b42269"
# With stage.rs, and base with native.rs too.
BASE_STAGE, B_STAGE = "e1da7c375842dd14fedb56ca412ac6a9e22d7051", "f65b1333a23ec811c45d037824dfd3be06a8a5f7"
BASE_NATIVE = "457f1866c8482518e2811aaf223991f7b631969e"
TREES = [f"{t}  {a}: {n}" for a, own, stage in (("base", BASE, BASE_STAGE), ("b", B, B_STAGE)) for t, n in
         [(START, "start"), (PRODUCT, "product"), (BASE, "with the new tests")] + [(B, "with the new code")] * (a == "b") + [(own, "after the programs"), (stage, "with the diagnostic"), (stage, "after the diagnostic")]
         + [(BASE_NATIVE, "with the test program"), (BASE_NATIVE, "after the test program")] * (a == "base")]
PROGRAMS = [f"{arm}/{name}.exe" for arm in ("base", "b") for name in ("clept-window", "clept", "stage")] + ["native.exe"]
CHECKS = [(name, arm) for arm in ("base", "b") for name in ["core", "clippy", "test", "product", "stage"] + ["native"] * (arm == "base")]
KIT = ["product.patch", "tests.patch", "text.patch", "native.rs", "stage.rs", "build.sh", "run.sh", "judge.py"]
# Of src/win/formats.rs. The last three came with the text patch and have to hold for the old code too.
TESTS = ["a_picture_becomes_a_bitmap_of_every_byte", "a_picture_that_is_cut_has_no_bitmap_or_the_whole_one", "a_block_that_windows_refuses_is_an_error",
         "text_and_files_keep_their_formats", "text_and_files_have_these_units", "broken_text_is_read_as_the_standard_library_does", "long_text_is_what_the_old_way_made"]
ORDERS = [("base", "b", "again"), ("b", "again", "base"), ("again", "base", "b"), ("base", "again", "b"), ("b", "base", "again"), ("again", "b", "base")]
TRIPLES = [(block, arm) for block in range(1, 31) for arm in ORDERS[(block - 1) % 6]]
CURVES = [(1, "base"), (1, "b"), (2, "b"), (2, "base"), (3, "base"), (3, "b")]
STEPS = (["clean"] + [f"{s}-{a}" for a in ("base", "b") for s in ("own", "clips", "limits")] + [f"{s}-{n}-{a}" for s in ("stage", "use") for n, a in TRIPLES]
         + [f"curve-{n}-{a}" for n, a in CURVES] + ["room-base", "room-b", "refuse-base", "refuse-b", "finished"])
SIZES, BIG, MS, MIB = (10, 4096, 25_000_000), 25_000_000, 1000, 1 << 20
SAVING, ROOM = 40_000_000, 65_000_000
# The limits in run.sh, for each step, and in native.rs, for a pick and for the refusal.
STEP_S, PICK_S, REFUSE_S = 180, 15, 60
# How a refused Vec ends the nightly's program. JOB_OBJECT_MSG_PROCESS_MEMORY_LIMIT, _JOB_MEMORY_LIMIT, _NEW_PROCESS.
NO_MEMORY, OVER_LIMIT, OVER_JOB, JOINED = 0xC000001D, 9, 10, 6
# _ACTIVE_PROCESS_ZERO, _EXIT_PROCESS, _ABNORMAL_EXIT_PROCESS.
GONE = (4, 7, 8)
CASES = ("text", "files", "rich", "plain")
PLAN = ([dict(step="clean", refused=4)]
        + [p for a in ("base", "b") for p in [dict(step="clips", arm=a, case=c) for c in CASES] + [dict(step="limits", arm=a, case=c) for c in ("most", "above")]]
        + [dict(step="stage", arm=a, block=n) for n, a in TRIPLES] + [dict(step="use", arm=a, block=n, letters=s) for n, a in TRIPLES for s in SIZES]
        + [dict(step="curve", arm=a, block=n) for n, a in CURVES] + [dict(step=s, arm=a) for s in ("room", "refuse") for a in ("base", "b")])
PUT = dict(owner=bool, right=bool, formats=list, sizes=list)
PICK = dict(us=int, before=int, peak_before=int, peak=int, rest=int, size=int, owner=bool, right=bool)
LIMITED = dict(tray=int, picker=int, job_before=list, early=list, late=list, before=int, peak_before=int, limit=int, ms=int, job_peak=int, job_after=list, peak=int)
KEYS = dict(clean={}, clips=dict(captured=bool, **PUT), limits=dict(given=int, kept=bool, **PUT), use=PICK, curve=dict(samples=int, **PICK),
            stage=dict(ns_10=int, ns_4096=int, ns_big=int, before=int, peak_before=int, peak=int, right=bool),
            room=dict(**LIMITED, **PUT), refuse=dict(**LIMITED, ended=(int, type(None)), warnings=int, **dict.fromkeys(("right_words", "untouched", "old_text", "not_pasted", "not_moved", "alive", "again"), bool)))
# What Clept has to put there, in this order: the numbers of Windows' own formats, the names of others. And their exact bytes,
# which native.rs compares one by one. check/check.py takes the lengths from the texts in native.rs.
PLACED = {"text": ["13"], "files": ["15"], "rich": ["13", "HTML Format", "Rich Text Format"], "plain": ["13"], "most": ["13"], "above": ["13"], "room": ["HTML Format"]}
LENGTHS = {"text": [48], "files": [88], "rich": [12, 35, 15], "plain": [12], "most": [50_000_000], "above": [12], "room": [BIG]}
# What Windows may add for text: CF_TEXT, CF_OEMTEXT and CF_LOCALE. Not asked for, as they are its own.
ADDED = {"1", "7", "16"}

def row_of(line, plan):
    """The row, when it is the one that the plan has here."""
    def once(pairs):
        assert len({k for k, _ in pairs}) == len(pairs), "a key twice"
        return dict(pairs)
    r = json.loads(line, object_pairs_hook=once)
    keys = KEYS[plan["step"]]
    assert type(r) is dict and set(r) == {*plan, *keys}, "other keys"
    assert all(type(r[k]) is type(v) and r[k] == v for k, v in plan.items()), "not the one that belongs here"
    for k, kind in keys.items():
        assert type(r[k]) in (kind if type(kind) is tuple else (kind,)), f"another type of {k}"
        assert type(r[k]) is not int or r[k] >= 0, f"{k} is below 0"
    assert all(type(f) is str for f in r.get("formats", [])) and all(type(s) is int for s in r.get("sizes", [])), "other formats or sizes"
    whole = lambda numbers: type(numbers) is list and all(type(n) is int and n >= 0 for n in numbers)
    assert all(whole(r.get(k, [])) for k in ("job_before", "job_after")) and all(whole(m) and len(m) == 3 for k in ("early", "late") for m in r.get(k, [])), "other processes or messages"
    return r

def faults_of(r):
    """What the user would see go wrong in this row. The same for each arm."""
    step, faults = r["step"], []
    if step in ("clips", "limits", "room"):
        case = r.get("case", "room")
        placed = PLACED[case]
        faults += [k for k in ("owner", "right") if not r[k]]
        rest = [f for f in r["formats"] if f not in placed]
        if [f for f in r["formats"] if f in placed] != placed or len(set(rest)) != len(rest) or not set(rest) <= ADDED: faults.append(f"formats {r['formats']}")
        if r["sizes"] != LENGTHS[case]: faults.append(f"sizes {r['sizes']}")
    if step in ("use", "curve"):
        faults += [k for k in ("owner", "right") if not r[k]]
        if r["size"] != 2 * r.get("letters", BIG) + 2: faults.append(f"size {r['size']}")
    if step == "stage" and not r["right"]: faults.append("right")
    if step == "refuse" and r["arm"] == "b":
        faults += [k for k in ("right_words", "untouched", "old_text", "not_pasted", "not_moved", "alive", "again") if not r[k]]
        if r["ended"] is not None: faults.append(f"Clept ended with {r['ended']:#x}")
        if r["warnings"] != 1: faults.append(f"{r['warnings']} warnings")
    return faults

def doubts_of_limit(r):
    """What of the supplement's R1 to R5 and R7 is not shown, for `room` and `refuse`."""
    tray, doubts, refused = r["tray"], [], r["step"] == "refuse"
    if not tray or not r["picker"] or tray == r["picker"]: doubts.append(f"tray {tray} and picker {r['picker']} are not two processes")
    if r["job_before"] != [tray]: doubts.append(f"the job had {r['job_before']} and not the tray alone")
    if r["job_after"] != [tray] and not (refused and r["ended"] is not None and r["job_after"] == []): doubts.append(f"the job had {r['job_after']} afterwards")
    # 0 is for messages about the job as a whole.
    if any(m[1] not in (0, tray) for m in r["early"] + r["late"]): doubts.append("Windows told of another process")
    if any(m[0] != JOINED for m in r["early"]): doubts.append(f"messages before Enter: {r['early']}")
    if any(m[0] == OVER_JOB for m in r["late"]): doubts.append("another limit was hit, that of the job")
    if r["limit"] != r["before"] + ROOM: doubts.append("another limit")
    if not r["peak_before"] < r["before"] + BIG - MIB: doubts.append("the highest commit before Enter could have been the item")
    if not 0 < r["ms"] < (REFUSE_S if refused else PICK_S) * 1000: doubts.append(f"{r['ms']} ms are not possible")
    if refused:
        if not any(m[:2] == [OVER_LIMIT, tray] and m[2] <= r["ms"] for m in r["late"]): doubts.append("Windows did not say that it refused the tray memory by then")
        if any(m[0] not in (OVER_LIMIT, OVER_JOB, *(() if r["alive"] else GONE)) for m in r["late"]): doubts.append(f"messages after Enter: {r['late']}")
        # commit + request > limit and commit <= highest, so what was refused is larger than this difference.
        if not r["before"] + BIG - MIB <= r["job_peak"] < r["limit"] - MIB: doubts.append(f"the job's highest commit {r['job_peak']} does not say that the item was read and something big refused")
    else:
        if any(m[0] != JOINED for m in r["late"]): doubts.append(f"messages after Enter: {r['late']}")
        for k in ("peak", "job_peak"):
            if not r["before"] + 2 * BIG - MIB <= r[k] <= r["limit"]: doubts.append(f"{k} {r[k]} is not that of the item and its block")
    return doubts

def doubts_of(r, free):
    """What makes the row no measurement, whoever is right. `free` is all the memory that the machine could give at the start, in bytes."""
    step, doubts = r["step"], []
    if step == "clips" and not r["captured"]: doubts.append("not taken in")
    if step == "limits":
        given = {"most": 50_000_000, "above": 50_000_002}[r["case"]]
        if r["given"] != given: doubts.append(f"Windows gives {r['given']} bytes for {given}, so the limit is not where it was looked for")
        elif r["kept"] != (r["case"] == "most"): doubts.append("kept" if r["kept"] else "not kept")
    ended = step == "refuse" and r["ended"] is not None
    doubts += [f"{k} is 0" for k in ("before", "peak_before", "peak", "job_peak", "rest") if r.get(k) == 0 and not (k == "peak" and ended)]
    doubts += [f"{k} {r[k]} is more than the machine had" for k in ("peak", "job_peak", "rest") if r.get(k, 0) > free]
    if "peak_before" in r and not (r["before"] <= r["peak_before"] and (ended or r["peak_before"] <= r["peak"])): doubts.append("a highest value fell")
    # The highest value has to come from what is measured, not from before.
    if (step in ("stage", "curve") or r.get("letters") == BIG) and r["peak"] <= r["peak_before"]: doubts.append("the highest value was there before")
    if step in ("use", "curve"):
        if not 0 < r["us"] < PICK_S * 1_000_000: doubts.append(f"{r['us']} us are not possible")
        # Clept holds the item while it makes the block.
        if r.get("letters", BIG) == BIG and r["peak"] - r["before"] < 3 * BIG - MIB: doubts.append("item and block take more than it grew by")
    if step == "stage":
        # The calls that stage.rs makes of each.
        if 0 in (r["ns_10"], r["ns_4096"], r["ns_big"]) or 10_000 * r["ns_10"] + 1_000 * r["ns_4096"] + r["ns_big"] >= STEP_S * 10**9: doubts.append("the times are not possible")
        if r["before"] < BIG: doubts.append("the clip was not in memory")
        if r["peak"] - r["before"] < 2 * BIG + 2: doubts.append("the block takes more than it grew by")
    if step in ("room", "refuse"): doubts += doubts_of_limit(r)
    if step == "refuse":
        if ended == (r["warnings"] > 0) or ended and (r["alive"] or r["right_words"] or r["peak"]) or r["again"] and not r["alive"]: doubts.append("it says that Clept ended and that it did not")
        if r["arm"] == "base" and r["ended"] != NO_MEMORY: doubts.append(f"the old code did not end as a refused Vec does, but with {r['ended']}, so the limit or this step shows nothing")
        if r["arm"] == "base" and not (r["not_pasted"] and r["not_moved"]): doubts.append("the old code pasted or moved the item, so it did not end while making the block")
        if r["arm"] == "b" and r["warnings"] and not r["before"] + BIG - MIB <= r["peak"] <= r["limit"]: doubts.append(f"the highest commit {r['peak']} does not say that the item was read and the block refused")
    return doubts

def tests_of(log):
    """What `cargo test` ran: for each program of tests the outcome of each test. And what in the log does not fit together.

    libtest writes `test <name> ... `, the outcome and the end of the line one by one. What a program under test writes can come
    between them, in whole lines, so an outcome stands right after the dots or at the start of a later line."""
    programs, doubts = [], []
    parts = re.split(r"^running (\d+) tests?\n", log, flags=re.M)
    if len(parts) == 1: doubts.append("no program of tests")
    if "test result: " in parts[0]: doubts.append("a result before the first program")
    for i, (count, part) in enumerate(zip(parts[1::2], parts[2::2]), 1):
        ran, *ends = part.split("\ntest result: ")
        names = re.split(r"^test (.+?) \.\.\. ", ran, flags=re.M)
        tests = [(name, re.findall(r"^(ok|FAILED|ignored)", rest, re.M)) for name, rest in zip(names[1::2], names[2::2])]
        doubts += [f"program {i}: {name} has the outcomes {found}" for name, found in tests if len(found) != 1]
        tests = sorted((name, *found) for name, found in tests)
        programs.append(tests)
        lines = r"(?:[^\n]*\n)*?"
        end = re.match(rf"{lines}ok{lines}\. (\d+) passed; 0 failed; (\d+) ignored; 0 measured; 0 filtered out", ends[0]) if len(ends) == 1 else None
        if not end: doubts.append(f"program {i} does not say ok, once"); continue
        said, seen = (int(count), int(end[1]), int(end[2])), (len(tests), *(sum(t[1:] == (o,) for t in tests) for o in ("ok", "ignored")))
        if seen != said: doubts.append(f"program {i}: tests, ok and ignored are {seen}, and it says {said}")
    return programs, doubts

def median(numbers): return sum(sorted(numbers)[14:16]) / 2
def spread(numbers): return max(abs(sorted(numbers)[9]), abs(sorted(numbers)[20]))

def judge(programs, evidence, say=print):
    programs, evidence, missing, wrong = pathlib.Path(programs), pathlib.Path(evidence), [], []
    def lines(path):
        try: text = path.read_text("utf-8")
        except (OSError, ValueError): missing.append(f"no {path.name}"); return []
        if text and not text.endswith("\n"): missing.append(f"{path.name} is cut")
        return text.splitlines()
    def hashes(path, names):
        found = [re.fullmatch(r"([0-9a-f]{64}) [ *](.+)", line) for line in lines(path)]
        if not all(found) or [m[2] for m in found] != names: missing.append(f"{path.name} does not have the hash of each file, once"); return None
        return [m[1] for m in found]

    # The build. Base is the ruler: only when it passes does a failure of b say something about b.
    if lines(programs / "trees.txt") != TREES: missing.append("trees.txt has other trees")
    hashes(programs / "kit.sha256", KIT)
    checks = lines(programs / "checks.txt")
    if checks != [f"{n} {a} 0" for n, a in CHECKS]:
        missing.append(f"checks: {len(checks)} of {len(CHECKS)}, the last is {checks[-1:]}")
        last = re.fullmatch(r"(clippy|test) b [1-9]\d*", checks[-1]) if checks else None
        if last and [*checks[:-1], f"{last[1]} b 0"] == [f"{n} {a} 0" for n, a in CHECKS[:len(checks)]]: wrong.append(f"{last[1]} of b failed where base passed")
    ran = {}
    for arm in ("base", "b"):
        ran[arm], doubts = tests_of("".join(line + "\n" for line in lines(programs / "logs" / f"test-{arm}.txt")))
        missing.extend(f"test-{arm}: {d}" for d in doubts)
        passed = [t[0] for program in ran[arm] for t in program if t[1:] == ("ok",)]
        for test in TESTS:
            if passed.count(f"win::formats::tests::{test}") != 1: missing.append(f"test-{arm}: {test} did not pass once")
        say(f"tests of {arm}: {len(passed)} passed in {len(ran[arm])} programs")
    if ran["base"] != ran["b"]: missing.append("the two arms ran other tests")

    # The run.
    steps = lines(evidence / "steps.txt")
    if steps != [f"{s} 0" for s in STEPS]: missing.append(f"steps: {len(steps)} of {len(STEPS)}, the last is {steps[-1:]}")
    for s in steps:
        if re.fullmatch(r".*-b [1-9]\d*", s): missing.append(f"ENDED IN B: {s}. Its log has to be read before anything is said about b")
    for folder in (programs, evidence):
        if (folder / "stopped.txt").exists(): missing.extend(lines(folder / "stopped.txt"))
    free, had = lines(evidence / "free-kib.txt"), 0
    if len(free) != 1 or not re.fullmatch(r"[0-9]{1,18}", free[0]) or int(free[0]) < 4_000_000: missing.append(f"free memory: {free}")
    else: had = int(free[0]) * 1024
    built, before, after = (hashes(path, PROGRAMS) for path in (programs / "programs.sha256", evidence / "before.sha256", evidence / "after.sha256"))
    if not built == before == after: missing.append("the programs are not the same from the build to the end")
    if built and (built[0] != built[3] or len(set(built)) != 6): missing.append("the programs: one window for both, and two trays and two diagnostics")

    # A bad row does not hide the others: what came before the end of a run is still looked at.
    written, rows = lines(evidence / "rows.jsonl"), {}
    if len(written) != len(PLAN): missing.append(f"rows: {len(written)} of {len(PLAN)}")
    for i, (line, plan) in enumerate(zip(written, PLAN)):
        try: rows[i] = row_of(line, plan)
        except (AssertionError, ValueError, RecursionError) as why: missing.append(f"row {i + 1}: {why}")
    base_wrong = set()
    key = lambda r, arm=None: (arm or r["arm"], r["step"], r.get("case"), r.get("block"), r.get("letters"))
    table = {key(r): r for r in rows.values() if r["step"] != "clean"}
    for r in sorted(table.values(), key=lambda r: r["arm"] == "b"):
        name, what = " ".join(str(k) for k in key(r) if k is not None), (r["step"], r.get("case"), r.get("letters"))
        missing.extend(f"{name}: {d}" for d in doubts_of(r, had))
        faults = faults_of(r)
        if faults and r["arm"] != "b": missing.append(f"{name}: {', '.join(faults)}"); base_wrong.add(what)
        elif faults and what in base_wrong: missing.append(f"{name}: {', '.join(faults)}, and base is wrong there too")
        elif faults: wrong.append(f"{name}: {', '.join(faults)}")
    grown = [table[arm, "refuse", None, None, None] for arm in ("base", "b") if (arm, "refuse", None, None, None) in table]
    if len(grown) == 2:
        old, new = (r["job_peak"] - r["before"] for r in grown)
        for r in grown: say(f"refusal in {r['arm']}: before {r['before']}, highest {r['job_peak']}, so more than {r['limit'] - r['job_peak']} bytes were refused, after {r['ms']} ms")
        # b is refused at the first request of its encoder, so this is what reading takes.
        if old <= new + MIB and not (2 * BIG - MIB <= new <= old + MIB): missing.append(f"refuse base: it grew by {old} bytes and reading alone takes {new}, so it may have ended while reading")
    for r in (r for r in table.values() if r["step"] == "curve"):
        name = f"{r['block']}-{r['arm']}.csv"
        curve = [re.fullmatch(r"(\d+),(\d+)", line) for line in lines(evidence / "curves" / name)]
        if len(curve) != r["samples"] or len(curve) < 20 or not all(curve): missing.append(f"{name}: not the samples of its row"); continue
        times, bytes_ = [int(m[1]) for m in curve], [int(m[2]) for m in curve]
        if times != sorted(times): missing.append(f"{name}: the time goes back")
        # pick() stands still for 2 s before Enter and waits 1 s at the end.
        if not r["us"] + 3_000_000 <= times[-1] < STEP_S * 1_000_000 or 0 in bytes_: missing.append(f"{name}: samples that are not possible")
        if max(bytes_) > r["peak"]: missing.append(f"{name}: a sample is above the highest value of Windows")
        say(f"curve {name}: {len(curve)} samples, before {r['before']}, highest seen {max(bytes_)}, highest of Windows {r['peak']}, 1 s later {r['rest']}")

    def of(step, value, letters=None):
        """The value of each block for base, b and again."""
        return [[value(table[arm, step, None, n, letters]) for n in range(1, 31)] for arm in ("base", "b", "again")]
    def compare(name, values, unit=1):
        base, b, again = values
        d, c = [y - x for x, y in zip(base, b)], [y - x for x, y in zip(base, again)]
        say(f"{name}: base {median(base) / unit:.3f}, b {median(b) / unit:.3f}; b - base {median(d) / unit:+.3f} (from {min(d) / unit:.3f} to {max(d) / unit:.3f}); again - base {median(c) / unit:+.3f}, S {spread(c) / unit:.3f}")
        return median(d), spread(c)
    unclear = []
    whole = all((arm, step, None, n, s) in table for arm in ("base", "b", "again") for n in range(1, 31) for step, sizes in (("stage", (None,)), ("use", SIZES)) for s in sizes)
    if whole:
        saved = -compare("DIAGNOSTIC memory of the encoder, 25,000,000 letters, MB", of("stage", lambda r: r["peak"] - r["before"]), 1e6)[0]
        say(f"DIAGNOSTIC saving {saved:.0f} bytes, needed {SAVING}")
        if saved < SAVING: wrong.append(f"the encoder saves {saved:.0f} bytes and not {SAVING}")
        for size in ("10", "4096"):
            d, s = compare(f"DIAGNOSTIC time of the encoder, {size} letters, us", of("stage", lambda r: r[f"ns_{size}"]), 1e3)
            if d > 1000 * MS + s: wrong.append(f"the encoder is {d:.0f} ns slower for {size} letters")
        compare("DIAGNOSTIC time of the encoder, 25,000,000 letters, ms. Told only", of("stage", lambda r: r["ns_big"]), 1e6)
        for size in SIZES:
            d, s = compare(f"time from Enter, {size} letters, ms", of("use", lambda r: r["us"], size), 1e3)
            if d > MS + s: wrong.append(f"{size} letters come {d / 1e3:.2f} ms later, with a spread of {s / 1e3:.2f} ms")
            if size != BIG and s > MS: unclear.append(f"{size} letters: the spread {s / 1e3:.2f} ms is above 1 ms, so this machine cannot show 1 ms")
        for what, text in (("peak", "highest"), ("rest", "one second later")):
            d, _ = compare(f"whole program, {text}, 25,000,000 letters, MB", of("use", lambda r: r[what], BIG), 1e6)
            if d > MIB: wrong.append(f"the whole program has {d:.0f} bytes more, {text}")
            if what == "peak":
                say(f"whole-program saving {-d:.0f} bytes")
                if -d < SAVING: say("NOT SHOWN FOR THE WHOLE PROGRAM: the saving of the encoder is not the gain of a user")
    for line in wrong: say("WRONG IN B:", line)
    for line in missing + unclear: say("MISSING:", line)
    if (missing or unclear) and wrong: say("The run is not whole, so this is no verdict on b. But b was wrong where base was not, see above")
    # A failed check of b ends the build, and that is the one thing that is then missing for a reason.
    if any(w.endswith("where base passed") for w in wrong): return "FAIL"
    return "INCOMPLETE" if missing or unclear else "FAIL" if wrong else "PASS"

if __name__ == "__main__":
    sys.stdout.reconfigure(errors="backslashreplace")
    try: verdict = judge(sys.argv[1], sys.argv[2])
    except Exception as why: print("MISSING: the judge broke:", repr(why)); verdict = "INCOMPLETE"
    print("VERDICT:", verdict)
    sys.exit({"PASS": 0, "FAIL": 1, "INCOMPLETE": 2}[verdict])
