import type { Metadata } from 'next';
import { MeasurementTables, SpeedRace } from '@/components/site/benchmark-explorer';
import { NotComparedTable, OutcomeTable } from '@/components/site/benchmark-tables';
import { PageHeader, Paragraphs, Points, RelatedLinks, Rich } from '@/components/site/primitives';
import { COMPARED, NOT_COMPARED, RESULTS_URL } from '@/lib/site/benchmarks';
import { BENCHMARKS } from '@/lib/site/copy';

export const metadata: Metadata = { title: BENCHMARKS.title, description: BENCHMARKS.description };

export default function BenchmarksPage() {
  return (
    <article className="article article-benchmarks">
      <PageHeader {...BENCHMARKS} />
      <div>
        <Paragraphs texts={BENCHMARKS.intro} />
      </div>

      <section id="race">
        <h2>Speed race</h2>
        <SpeedRace setups={COMPARED} />
        <Paragraphs texts={BENCHMARKS.race} className="docs-note" />
      </section>

      <section id="outcome">
        <h2>Against the best rival</h2>
        <OutcomeTable />
      </section>

      <section id="tables">
        <h2>Full measurements</h2>
        <MeasurementTables setups={COMPARED} />
        <Paragraphs texts={BENCHMARKS.tables} className="docs-note" />
      </section>

      {NOT_COMPARED.length > 0 ? (
        <section id="not-compared">
          <h2>Not compared</h2>
          <p>
            <Rich>{BENCHMARKS.notCompared}</Rich>
          </p>
          <NotComparedTable />
        </section>
      ) : null}

      <section id="limits">
        <h2>Limits</h2>
        <Points points={BENCHMARKS.limits} />
      </section>

      <section id="methodology">
        <h2>Methodology</h2>
        <ol>
          {BENCHMARKS.method.map((step) => (
            <li key={step}>
              <Rich>{step}</Rich>
            </li>
          ))}
        </ol>
      </section>

      <section id="data">
        <h2>Data and sources</h2>
        <p>
          <a href={RESULTS_URL} download>
            benchmark-results.json
          </a>
          <Rich>{BENCHMARKS.data}</Rich>
        </p>
        <Paragraphs texts={BENCHMARKS.sources} />
      </section>

      <RelatedLinks
        links={[
          { href: '/docs/benchmarks/', label: 'Read the benchmark reference' },
          { href: '/speed/', label: 'See real-hardware Windows measurements' },
          { href: '/install/', label: 'Install Clept' },
        ]}
      />
    </article>
  );
}
