# website

the landing pages and the docs, made with next.js and [fumadocs](https://fumadocs.dev). the build writes plain files to `out/`.

it needs node.js 22 or newer, npm and python 3:

```sh
cd website
npm ci
npm run typecheck
npm run build
npm run verify
```

`npm run dev` opens the site on port 3000, and `npm start` serves what the build wrote. `npm run verify` checks that every page is there, that no link inside the site is broken and that the benchmark numbers follow from their trials.

| where | what |
| --- | --- |
| `content/docs/` | the docs |
| `lib/site/copy.ts` | the text of the landing pages |
| `lib/site/measurements.ts` | the times and the memory. change them with `docs/build-record.md` |
| `components/site/list-demo.tsx` | the list to try on the first page. it follows `window/src/main.rs` |
| `public/benchmarks/benchmark-results.json` | the results behind the benchmark pages. `scripts/export-benchmarks.py` writes it from checked runs, never by hand |
