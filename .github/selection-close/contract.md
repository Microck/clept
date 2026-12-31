# selection-close-native-v2: contract

Written 2026-12-31, before the code. It replaces the contract c8d2875c of `selection-close-native`, after the review `mac-selection-close-review` (seal 02ca7a3c). Offline. Only this folder is written. It approves nothing and allows no commit, push or dispatch.

**Question.** On a hosted Mac: does the list open again when a Show comes in the turn of a pick, and does the tray hear of the close after it? And can the tests see each of the two faults?

The product is the archive and tree of `inputs.json`. `trees.json` in the kit names its tree. Today that is the PROVISIONAL 18053e82, for rehearsal only.

## Rules

1. `keys.py` and the three patches are byte for byte those of the first kit. `once.py` changes in one place, rule 2. No test, text, time limit or verdict changes otherwise. A needed change to the product or a patch stops this work and is reported.
2. **Step 4 has patience.** Its test kills the tray and does not wait for the picker, which ends by itself a moment later. So `once.py` looks for processes of the test's group for up to 10 seconds, as `build.yml` does, and counts only what is left then. All other steps are looked at once and at once. Every record says how long the wait was, 0 without one.
3. One job on `macos-15`, on perf/desktop, by hand, with `desktop_mode` profile and no build, rivals or verify. First attempt only. A second attempt is red, not skipped. No secret, and no token but the read-only one with which checkout fetches the public code.
4. The commit has one parent, and that parent's tree is exactly the pinned product. The commit adds only `.github/selection-close/` and changes only `.github/workflows/bench.yml`. All else is refused before a build. The judge asks the same again: it works out the id of both commits from their text, and the tree of the commit from the product's files and the kit.
5. Three fresh folders, one for each arm: tests, no-closing, no-report. Each must not exist before, gets its source from the parent, has nothing ignored in it at the start, and builds everything of its own, also the core. Only cargo's downloaded sources, the compilers and the checkout's `.git` are shared.
6. The source tree of an arm is worked out from all its files right after the patch, after each build, and after step 8.
7. **Order: build, Clippy, all unit tests, steps 1, 2, 3, the two controls, steps 5, 6, 7, 8, and step 4 last.** Each stage and step starts once, and only when all before it ended as asked.
8. Every program that a step starts is known by its hash from the build, before and after that step. The three apps are different files. One test program serves all guest steps.
9. Keys are read and Cmd is lifted before each guest step, after step 8, and after step 4. A held key or a running Clept or TextEdit stops the stage. Whatever was found held or running before the lift is named in the verdict, also when it is gone afterwards.
10. After step 8 it is written down which processes of these folders still run and which crash reports of Clept there are, 5 seconds later. Both have to be none. With that the answer to the question is complete, and nothing of step 4 can change it.
11. Step 4 alone gets a throwaway keychain, made as in `build.yml`. Afterwards it is gone, and the earlier default and list are back. Its name may not stand among the earlier or the restored ones. **Its password is never written:** when making or opening it fails, only the subcommand and its exit are named.
12. At the end what still runs is ended by number. The last look for processes, the state of the keychains and the crash reports go into one record, and nothing is looked at after that. The clearing up is red only when it cannot write this record.
13. The judge wants exactly the listed files and works every verdict out again from the raw output.

## Answers

| First line | Exit | When |
| --- | --- | --- |
| SHOWN | 0 | Steps 1, 2, 3, 5, 6, 7 and 8 as asked, everything in order |
| NO | 1 | One of steps 1 to 3 is FAILED by `once.py`, with everything before it in order |
| NO ANSWER | 2 | All else, also a control that did not fail at its own text |

| Second line, step 4 | When |
| --- | --- |
| PASSED | It passed, and keys, processes, keychains and crash reports are in order afterwards |
| FAILED | `once.py` says FAILED, and the keychains are back. A TextEdit that had to be ended changes nothing |
| INCONCLUSIVE | All else, also when it did not run |

The second line never changes the first or the exit, so the colour of the job is that of the first line. FAILED in step 4 is a finding about an old test, which also happens when TextEdit is slow, and not by itself about the two changes.

A stage of `job.py` ends with 0, or 1 when a step is FAILED, or 2 when a step is otherwise not as asked, or **3 when `job.py` or a command that it needs stops**. 3 is never an answer.

## The pre-check

A commit of its own with the same condition and no new trigger or input. It never presses a key, starts no app, makes no keychain and builds no control. It builds the core, runs Clippy with warnings as errors, all unit tests, builds both test programs and runs step 1. Its answers are PRE-CHECK GOOD (0), NO (1) when step 1 is FAILED, and NO ANSWER (2). It is never SHOWN.

## Later products and limits

A later product changes only `inputs.json`: the archive, its hash and four trees. If a patch no longer applies without fuzz or a moved line, or another file has to change, that needs a review of its own.

No check here says that this machine is GitHub's. What needs that is listed as not run. Nothing here shows that a paste goes on after `closed`, or anything on Windows, Linux, speed or memory. G6, G10, P4, P6 and P11 stay failed, 86f1e82d and all other INCONCLUSIVE or NO runs stay as they are. SHOWN allows no release.
