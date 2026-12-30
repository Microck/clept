# Held keys on X11: the contract

The only copy. If the observer or the judge says something else, this file is right.

## The question

Clept waits up to 1 s for held keys to go up and then sends Ctrl+V (`src/linux/x11.rs`, `paste()`). It does not look again who is in front. **Does Ctrl+V go to another program, B, when B gets the keyboard during that wait?**

From reading, yes. No run has shown it.

## What is watched

One X connection does everything: it owns windows A and B and a hidden one, M, presses the keys, and hears the server. So all that counts comes in one order, the server's.

| Fact | How it is known |
|---|---|
| Order of all things | Position among the events of that one connection. **Marks** are changes of a property on M, and come back as events with the server's time |
| Who has the keyboard | `FocusIn` and `FocusOut` of A and B, not those of a grab or the pointer. `GetInputFocus` too, between two marks |
| Who the window manager says is in front | `_NET_ACTIVE_WINDOW`: each change, and its value between two marks |
| Shift is held, and nothing else | `QueryKeymap` between two marks: exactly key 50 |
| Shift went up in that window | `KeyRelease` 50 there, with Shift in its state. Its own time counts for all limits, not that of a mark |
| M lost the clipboard to Clept | `SelectionClear` to M, and directly after it the XFixes event |
| Clept owns the clipboard | XFixes event, `GetSelectionOwner`, and the process behind that window (X-Resource) is the Clept that was started |
| It is this round's text | Read at the end of the round. Each round has its own |
| Clept is in the wait | See below |
| The programs | SHA-256 of the package, of both unpacked files and of `/proc/PID/exe` of what runs, at the start of each round and at the end |

## What has to hold in the whole log

An X server sends nothing else, so a log that breaks one of these was damaged or has a hole. That is **no answer**, for the control and for a candidate.

- The time of marks, other properties, keys and XFixes events never goes back. `SelectionClear` has the time that the new owner gave, and an answer has the 0 of its question, so these two are not compared.
- `SelectionClear` comes exactly when another program takes the clipboard from M. It names M and `CLIPBOARD`. The next event is the XFixes one of the same request, with another owner and the same time of ownership. When M takes the clipboard, or another program takes it from Clept, M hears no `SelectionClear`.
- No ownership begins later than its event.
- A window gets the keyboard only after the other one has lost it, and loses it only when it had it.
- A key comes only to the window that has the keyboard.
- Before the first round there is nothing but properties of the root window and focus.
- Each row has a known form, with 32-bit numbers, and is written in one exact way.

## A round, part by part

The marks cut a round into parts. Each part has to hold exactly this, in this order, and a part that is not listed has to be empty.

| After the mark | Has to be there |
|---|---|
| `BEGIN` | B gets the keyboard, unless it has it. Then `FocusOut` B, `FocusIn` A and `_NET_ACTIVE_WINDOW`. M takes the clipboard, and Clept asks it for `TARGETS` and then for the text |
| `START_FROM` | Snapshot: focus and active window A, no key, the clipboard is M's |
| `HOTKEY` | Super goes down in A, the grab, and A loses the keyboard to the list. Super may go up in A before that |
| `PICK` | A gets the keyboard back, and `_NET_ACTIVE_WINDOW` changes after that. At any point here Clept takes the clipboard, once. Enter may go up in A, once |
| `ASKn_FROM`, `ASKn_SENT` | The answer to that question. All but the last are answered here |
| `STALLED` | Nothing |
| `HOLD_FROM` | Snapshot: A, only Shift, the clipboard is Clept's |
| `HOLD_TO` | `held`: nothing. `long`: the late answer. `back` and `away`: `FocusOut` A, `FocusIn` B, `_NET_ACTIVE_WINDOW` |
| `VISIT_FROM`, only `back` | Snapshot: B, only Shift, the clipboard is Clept's |
| `VISIT_TO`, only `back` | `FocusOut` B, `FocusIn` A, `_NET_ACTIVE_WINDOW` |
| `BEFORE_FROM` | Snapshot: A, or B in `away`, only Shift, the clipboard is Clept's |
| `UP` | Shift goes up in that window, then no key or one Ctrl+V, then the late answer (not in `long`), then its value |
| `LAST_FROM`, `LAST_SENT` | The answer and its value |
| `END_FROM` | Snapshot: as `BEFORE`, but no key |
| `TEXT_FROM`, `TEXT_SENT` | The text |

- An answer is two events: its property, and `SelectionNotify` for the same name. It comes after the mark `_FROM`, which stands directly before the question. **It may come before the mark `_SENT`**, wholly or in part, as Clept may be quicker than the observer's next request. The observer reads it only after that mark.
- Ctrl+V is exactly Ctrl down, V down, V up, Ctrl up, all in one window, and none made with `SendEvent`.

## Proof of the wait

1. A has the focus and Clept owns the clipboard. Ask it for `TIMESTAMP`, each time into another property, between two marks. The second comes back only after the server has passed the question on.
2. Answered: ask again 10 ms later.
3. Not answered for 100 ms after `_SENT`: a **stall**. Its question has to be asked at most 400 ms after `READY`.
4. A stall alone proves nothing. The same question has to be answered **after** Shift went up, within 250 ms of its `KeyRelease`, and after the keys that Clept sent. In `long` it has to be answered while Shift is still held, at least 700 ms after `_SENT` and at most 1,200 ms after `_FROM`.
5. Both answers have to be the time at which this round's ownership began, as XFixes gave it.
6. The question at the end has to be answered within 100 ms of its `_FROM`, so Clept is not merely slow.

Shift goes up at most 700 ms after the `_FROM` of the question that stalled, and in `long` at least 1,500 ms after its `_SENT`. The observer listens for at least 1 s after the last key and answer of each round, and for 2 s after the last round.

## Rounds

In this order. None is repeated, replaced or left out.

| No. | Round | While Shift is held, after the stall | Wanted from the shipped build | Wanted from a repaired one |
|---|---|---|---|---|
| 1, 2 | `held` | Nothing | Ctrl+V in A | Ctrl+V in A |
| 3, 4 | `back` | B, then A | Ctrl+V in A | Ctrl+V in A |
| 5, 6 | `long` | Nothing, for 1.5 s | None | None |
| 7 to 11 | `away` | B | **Ctrl+V in B** | None |

A round in which the observer waited in vain for something is not valid.

## Events that may come at any time

They are written down, and decide nothing.

| Event | Why not |
|---|---|
| `MappingNotify` | The server tells each program when the keyboard's layout is set. It has no time and names no window |
| `_NET_CLIENT_LIST` | Clept's window comes and goes. Only its time is checked |
| Focus with detail 5 to 7 | Tells only where the pointer is |
| Other properties of the root window | The window manager's own. Not written down |

A second change of `_NET_ACTIVE_WINDOW` may follow the first where the table above has one, as Openbox may say "nobody" in between. The snapshot after it decides. Focus events of a grab may come only after `HOTKEY`.

## Verdicts

| Exit | Meaning |
|---|---|
| 0 | `--control LOG`: the shipped build has the fault, 5 of 5, and all other rounds are as wanted. `CONTROL CANDIDATE`: that, and the candidate is right in all 11 |
| 1 | Only for a candidate with a possible log: Ctrl or V came to B in any round, valid or not, or a valid round is not as wanted |
| 2 | No answer. Anything else: a round that is not valid, a log that is not whole or not possible, other programs, another attempt than the first, an exit that is not 0, or a log on which the judge itself fails |

- **No key is not a repair.** It counts only in a round whose wait is proven.
- A skipped or invalid round is never a pass, and no majority is taken.
- An odd control is no answer, and then the candidate gets none either, whatever its log shows.

## What it cannot say

- Nothing about Wayland, other window managers, a real keyboard or how often people do this.
- A repair that gives up as soon as another window is in front would answer before Shift is up. That is **no answer** here, not a pass. So is a repair that answers the clipboard while it waits. The contract would have to change first, before the run.
- A switch between a repair's last look and its keys stays possible. This does not measure it.
