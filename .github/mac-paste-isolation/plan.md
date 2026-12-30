# Does the regression test pass on the fix, when nothing is left held?

Written on 2026-12-30, before any start, and made stricter after a review, also before any start. It is a new study. The verdict of run 52834730291 stays THE FIX FAILS,
whatever comes out here. Not dispatched, and not to be without a separate go-ahead.

## Why

In 52834730291 `each_of_several_items_is_pasted` stopped on the candidate at "waited too long for the list", before
any paste. The shipped app had failed the same test just before, and nothing was let go or written down in between.
So the cause is unknown. A likely one: Cmd was still held, and the test sent Ctrl+Option+Cmd+V.

Two questions, answered apart:

1. **Clean set.** From a state measured as clean, does the shipped app stop at the second text each time, and does the
   candidate pass each time?
2. **Diagnostic.** Is a Cmd left by the shipped app enough to stop the candidate at the list?

## What runs

One job on a free macos-15 machine of GitHub, first attempt only. Nothing is built. The files are those of
52834730291, artifact 18274838917, checked before use:

| File | SHA-256 |
| --- | --- |
| the zip | `94693092ad3fd68f508b2b5e3cfb2f7d04f193717d634169f2171c20c167cb67` |
| control.tar | `ffa813ec1f5b864184d680fe0bab37d44450d234b402cd76e11a5eeded75021d` |
| candidate.tar | `b4ffad102c4d566e3aa677f041a6cfc7e1dc2a5bb4713325219a46f137dc8254` |
| build.json | `4daf0099b198842a38af2c3b655ff59e479972134f0a273f9d26480e2b6321e0` |
| tests | `43a2b582ebce6260ca5b05fc006188bfde00e50611577cacffe89ece2b4d33ad` |
| control program | `5ab9c3c6c231c7f3538183d7211f9ba219d5427de140dc90c2d0bb1d48436ad0` |
| candidate program | `7870987c66e4dd7a0dff14e4155fd4130ba4e631313d8b45ffe729d826d6cd60` |

GitHub deletes the artifact on 2027-01-06 at 20:48 UTC. After that this study cannot run as written.

Only `each_of_several_items_is_pasted` runs, 20 starts in this fixed order (S shipped, C candidate):

| Part | Order | Before each start |
| --- | --- | --- |
| clean set | C S S C S C C S | let go of Cmd, then check that it is clean |
| pair 1, 3, 5 | S C | clean before S. **No input at all** before C |
| pair 2, 4, 6 | S C | clean before S and before C |

The candidate goes first, so its first start has no Clept before it. Both orders occur in the clean set. Pairs 2, 4 and
6 are the comparison for 1, 3 and 5: same programs, order and pauses, and one key event of difference. They alternate,
so a machine that gets worse with time would show in both.

TextEdit is opened and ended once before the first start, as the first opening on a new machine is slow. No Clept is.
All starts are made whatever comes out. The only stop is a state that is not clean after letting go.

## What is written down

`keys.py` reads, without asking for a permission and without watching the keyboard:

- the modifiers and all 128 keys, in the HID state and in the session state
- the modifiers that macOS gives a new V event, which is never posted. The test adds exactly these to its shortcut
- how many key events of each kind macOS has counted, in both states
- whether a Clept or TextEdit runs

It does so three times per start: `found` before anything is let go, `before` right before the start, `after` right
after the test's process has ended. Letting go is one key 55 up without modifiers, and it is written down. The shell writes
down the exit code, and the hash and path of the app and the test before and after.

**Nothing held:** no modifier (Caps Lock, Shift, Ctrl, Option, Cmd, keypad, Help, Fn) in either state or on the new event,
and no key down. This is about keys only.

**Clean, before a start:** nothing held, and no Clept or TextEdit running. After a start only the keys count. The programs
are written down too, but they may still be closing then, so they decide nothing until the next start.

## Rules for the clean set

- **Shipped app, as expected:** exit 101, one panic at tests/macos.rs:111:9 with exactly "waited too long for both texts in
  TextEdit", and afterwards exactly Cmd in both states.
- **Candidate, passed:** exit 0, "1 passed", no panic, and nothing held afterwards.
- **A sound log:** the whole log is one announcement, one test, one status and one result that agree with each other and
  with the exit. Lines of macOS and Rune may stand between the name and the status, but none that speaks of a test, a panic or
  a result. A "waited too long" takes at least 15 s, as the test waits that long. A pass takes at least 2 s, the sleeps of the
  test alone. The process took at least as long as the log says. Anything else is no record of a pass or a failure.

| Verdict | When |
| --- | --- |
| THE CLEAN SET PASSES | all 8 starts are as above, and nothing below applies |
| THE CLEAN SET FAILS | any candidate start from a clean state fails in any way, a list that never opens and a Clept that never comes up included, or leaves something held. Those of pairs 2, 4 and 6 count too: they can take a pass away, never give one. Without a sound record of all three there is no pass either |
| INCONCLUSIVE | the shipped app does anything else, the record of a start is missing or extra, also of C in pairs 2, 4 and 6, or a hash, exit, log, time or state does not fit |

A candidate that failed in a sound record is FAILS even when another start is INCONCLUSIVE. Without the right kit,
package, permissions, system and attempt no start counts, a failed one neither.

## Rules for the diagnostic

It never changes the verdict above, apart from the takeaway just named.

| Verdict | When |
| --- | --- |
| SHOWN | in pairs 1, 3 and 5 Cmd was held in both states and on the new event from the end of S to the start of C, no key event was counted in between, and C stopped with exactly "waited too long for the list". And C passed in 2, 4 and 6 |
| REFUTED | in pairs 1, 3 and 5 Cmd was held in the same way, and C passed with nothing held afterwards |
| INCONCLUSIVE | anything else, a mix included |

The report says whether macOS counted the keys that the test posts. If not, the unchanged count proves nothing, and only
run.sh and the unchanged state speak for "no input".

## The whole study

Three lines: the clean set, the diagnostic, and whether the record is complete. The judge ends with 0 only when the clean set
passes, the diagnostic is SHOWN or REFUTED, and all 20 starts and the end marker are there and sound. A lost row is never
made up for by the others.

## What this can and cannot say

| | |
| --- | --- |
| Shown by SHOWN | On these programs, one key 55 up between S and C decides whether C opens its list |
| Inferred | That the shortcut went out as Ctrl+Option+Cmd+V. The new event's modifiers and the source of the test say so, but nobody reads the posted event |
| Not shown | That this happened in 52834730291. Its state was not written down, and cannot be any more |
| Not separated | Whether letting go works by clearing Cmd or by being any key event. There is no sham event here |
| Not visible | What a passing test left held before its own last keys: they clear Cmd. The test itself checks for Cmd and V in both states half a second after the second text, and a pass includes that check |
| Counts | 4 of 4 leaves room for a fault in up to 53% of starts, 7 of 7 for up to 35% (95%, one-sided) |

It measures no time, so it does not touch the 20 ms gate or the timed paste of a later A+B trial. macOS 26 and 27, a
normal start, a real keyboard and other layouts stay open.

## If it runs, and after

One dispatch. No second attempt, no more starts, no changed rule. All evidence is kept, whatever the verdict. The kit goes
into `.github/mac-paste-isolation/` with `workflow.patch`, and a later commit takes both away again.
