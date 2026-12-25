# Rules for agents

## The benchmark

`bench/README.md` says how it works.

- Never run the driver, the timer or a rival tool on a person's PC. They record every copy, overwrite the clipboard and press keys. Only the throwaway machines of GitHub Actions are for that. The one exception is the temporary account `clept-bench` on the owner's laptop, as `bench/windows/laptop.md` describes it, by hand and only after the owner said yes to that run. Never widen the check for it in `measure.ps1` or in the timer.
- Measure a rival again only when the timer, the driver, the version of Windows or that rival's version changed, or when a processor has no baseline yet. Always measure all five together, as the workflow does.
- Any change in `bench/timer` makes the stored baseline unusable, also a change of a comment. Collect such changes.
- Never weaken a metric, drop a trial or leave out a rival to make a number look better. If Clept loses, the report says so.
- NOT COMPARED is not a pass. Never write that Clept won a run that says so.
- Never claim that Clept is faster than a tool that draws with the graphics card because of the times from GitHub. Never mix those with the numbers of the laptop.
- Only the owner sets `BLOCKING` in `bench/gate.py`.
- Give a new rival a pinned version, its official download and its SHA-256, and write down every setting that differs from its default.
